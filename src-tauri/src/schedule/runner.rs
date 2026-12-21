//! The scheduler: decides which schedules are due ([`Scheduler::plan`], no IO besides loading
//! history), runs them ([`execute`]: a command in a Job through `util::stream`, or an Action),
//! and keeps their history. [`spawn`] is the thread that ties it to the app.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, Manager};

use super::cron::Zone;
use super::{format_local, next_run, LocalZone, RunWhat, ScheduleDef};
use crate::error::{CmdError, CmdResult};
use crate::state::AppState;
use crate::types::{RunRecord, ScheduleAlert};

/// Runs kept per schedule.
pub const HISTORY: usize = 50;
/// A run found later than this (PC asleep, Pilotlight busy) counts as missed: it is not run late.
pub const GRACE_MS: i64 = 60_000;
/// A catch-up run waits this long after Pilotlight starts (services started on launch come up first).
pub const CATCH_UP_DELAY_MS: i64 = 15_000;
/// The log rolls over to `<id>.log.1` past this size.
pub const LOG_MAX_BYTES: u64 = 1024 * 1024;
const TICK: Duration = Duration::from_millis(200);
const FLUSH_EVERY: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Schedule,
    Manual,
    CatchUp,
}

impl Trigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Trigger::Schedule => "schedule",
            Trigger::Manual => "manual",
            Trigger::CatchUp => "catch-up",
        }
    }
}

/// A run the caller must now execute.
pub struct Start {
    pub def: ScheduleDef,
    pub trigger: Trigger,
    pub cancel: Arc<AtomicBool>,
    /// Unix ms.
    pub started: i64,
}

#[derive(Default)]
struct Slot {
    /// `when` and `paused` as last planned: a change means the next run is worked out again.
    key: String,
    planned: bool,
    /// Unix ms.
    next_due: Option<i64>,
    catch_up: bool,
    running: Option<(i64, Arc<AtomicBool>)>,
    /// Oldest first.
    history: VecDeque<RunRecord>,
    dirty: bool,
    failing: bool,
    skipped: u64,
}

/// What the list shows about a schedule's runs.
pub struct Snapshot {
    pub next_due: Option<i64>,
    pub running_since: Option<i64>,
    pub last: Option<RunRecord>,
    pub failing: bool,
    pub skipped: u64,
}

pub fn history_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.runs.json"))
}

fn load_history(dir: &Path, id: &str) -> VecDeque<RunRecord> {
    std::fs::read_to_string(history_path(dir, id))
        .ok()
        .and_then(|t| serde_json::from_str::<VecDeque<RunRecord>>(&t).ok())
        .unwrap_or_default()
}

pub struct Scheduler {
    slots: Mutex<HashMap<String, Slot>>,
    /// Unix ms Pilotlight started.
    started: i64,
    stopping: AtomicBool,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new(crate::util::fs::now_ms() as i64)
    }
}

impl Scheduler {
    pub fn new(started_ms: i64) -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
            started: started_ms,
            stopping: AtomicBool::new(false),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Slot>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn slot<'a>(map: &'a mut HashMap<String, Slot>, dir: &Path, id: &str) -> &'a mut Slot {
        map.entry(id.to_string()).or_insert_with(|| {
            let history = load_history(dir, id);
            let failing = history
                .back()
                .is_some_and(|r| !r.ok() && r.outcome != "cancelled");
            Slot {
                history,
                failing,
                ..Default::default()
            }
        })
    }

    /// The runs due at `now_ms`, marked running. Works out each schedule's next run, skips a
    /// run when the previous one is still going, and never replays a backlog: a run found more
    /// than [`GRACE_MS`] late is missed (or, with `catch_up`, run once).
    pub fn plan(
        &self,
        defs: &[ScheduleDef],
        now_ms: i64,
        zone: &dyn Zone,
        dir: &Path,
    ) -> Vec<Start> {
        let mut map = self.lock();
        let mut starts = Vec::new();
        for def in defs {
            let slot = Self::slot(&mut map, dir, &def.id);
            let key = format!("{:?}|{}", def.when, def.paused);
            if !slot.planned {
                slot.planned = true;
                slot.key = key.clone();
                // Pilotlight was closed when a run was due: run once soon, if asked to
                if def.catch_up && !def.paused {
                    if let Some(last) = slot.history.back() {
                        let missed = next_run(&def.when, last.started.div_euclid(1000), zone)
                            .is_some_and(|n| n * 1000 + GRACE_MS < now_ms);
                        if missed {
                            slot.next_due = Some(now_ms.max(self.started + CATCH_UP_DELAY_MS));
                            slot.catch_up = true;
                        }
                    }
                }
            } else if slot.key != key {
                slot.key = key;
                slot.next_due = None;
                slot.catch_up = false;
            }
            if def.paused {
                slot.next_due = None;
                continue;
            }
            let now_s = now_ms.div_euclid(1000);
            let Some(due) = slot
                .next_due
                .or_else(|| next_run(&def.when, now_s, zone).map(|s| s * 1000))
            else {
                continue;
            };
            slot.next_due = Some(due);
            if now_ms < due {
                continue;
            }
            let mut trigger = if slot.catch_up {
                Trigger::CatchUp
            } else {
                Trigger::Schedule
            };
            slot.catch_up = false;
            slot.next_due = next_run(&def.when, now_s, zone).map(|s| s * 1000);
            if trigger == Trigger::Schedule && now_ms - due > GRACE_MS {
                if !def.catch_up {
                    continue;
                }
                trigger = Trigger::CatchUp;
            }
            if slot.running.is_some() {
                slot.skipped += 1;
                continue;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            slot.running = Some((now_ms, cancel.clone()));
            starts.push(Start {
                def: def.clone(),
                trigger,
                cancel,
                started: now_ms,
            });
        }
        // schedules deleted from pilotlight.json by hand: stop their runs
        let gone: Vec<String> = map
            .keys()
            .filter(|id| !defs.iter().any(|d| &d.id == *id))
            .cloned()
            .collect();
        for id in gone {
            if let Some((_, c)) = map.get(&id).and_then(|s| s.running.as_ref()) {
                c.store(true, Ordering::SeqCst);
            }
            map.remove(&id);
        }
        starts
    }

    /// "Run now": busy when a run is going.
    pub fn begin_manual(&self, def: &ScheduleDef, now_ms: i64, dir: &Path) -> CmdResult<Start> {
        let mut map = self.lock();
        let slot = Self::slot(&mut map, dir, &def.id);
        if slot.running.is_some() {
            return Err(CmdError::Busy(format!("{} is running already", def.label)));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        slot.running = Some((now_ms, cancel.clone()));
        Ok(Start {
            def: def.clone(),
            trigger: Trigger::Manual,
            cancel,
            started: now_ms,
        })
    }

    /// Records a finished run. `Some(failing)` when the schedule went from working to failing
    /// or back (cancelled runs do not count), so callers announce changes only.
    pub fn finish(&self, id: &str, rec: RunRecord) -> Option<bool> {
        let mut map = self.lock();
        let slot = map.get_mut(id)?;
        slot.running = None;
        let counts = rec.outcome != "cancelled";
        let ok = rec.ok();
        slot.history.push_back(rec);
        while slot.history.len() > HISTORY {
            slot.history.pop_front();
        }
        slot.dirty = true;
        if !counts {
            return None;
        }
        let was = slot.failing;
        slot.failing = !ok;
        (was != slot.failing).then_some(slot.failing)
    }

    /// Stops the current run of `id`, if any.
    pub fn cancel(&self, id: &str) -> bool {
        match self.lock().get(id).and_then(|s| s.running.as_ref()) {
            Some((_, c)) => {
                c.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    pub fn forget(&self, id: &str) {
        self.cancel(id);
        self.lock().remove(id);
    }

    pub fn snapshot(&self, dir: &Path, id: &str) -> Snapshot {
        let mut map = self.lock();
        let s = Self::slot(&mut map, dir, id);
        Snapshot {
            next_due: s.next_due,
            running_since: s.running.as_ref().map(|r| r.0),
            last: s.history.back().cloned(),
            failing: s.failing,
            skipped: s.skipped,
        }
    }

    /// Newest first.
    pub fn history(&self, dir: &Path, id: &str) -> Vec<RunRecord> {
        let mut map = self.lock();
        Self::slot(&mut map, dir, id)
            .history
            .iter()
            .rev()
            .cloned()
            .collect()
    }

    /// Writes the histories that changed.
    pub fn flush(&self, dir: &Path) {
        let mut map = self.lock();
        let dirty: Vec<(String, Vec<RunRecord>)> = map
            .iter_mut()
            .filter(|(_, s)| s.dirty)
            .map(|(id, s)| {
                s.dirty = false;
                (id.clone(), s.history.iter().cloned().collect())
            })
            .collect();
        drop(map);
        if dirty.is_empty() {
            return;
        }
        let _ = std::fs::create_dir_all(dir);
        for (id, h) in dirty {
            if let Ok(text) = serde_json::to_string(&h) {
                if let Err(e) =
                    crate::util::fs::write_atomic(&history_path(dir, &id), text.as_bytes())
                {
                    log::error!("cannot save the history of schedule {id}: {e}");
                }
            }
        }
    }

    /// Quit: no new runs, and the running ones are stopped.
    pub fn shut_down(&self, dir: &Path) {
        self.stopping.store(true, Ordering::SeqCst);
        for s in self.lock().values() {
            if let Some((_, c)) = &s.running {
                c.store(true, Ordering::SeqCst);
            }
        }
        self.flush(dir);
    }

    pub fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }
}

// ---- running one -------------------------------------------------------------------------------

/// Words that mark an error line in command output.
const ERROR_WORDS: &[&str] = &[
    "error",
    "exception",
    "fatal",
    "failed",
    "not recognized",
    "denied",
    "cannot",
    "could not",
];

/// Picks the line that explains a failure: the first one that looks like an error, else the
/// last line, else the exit code (pure).
#[derive(Default)]
pub struct ErrorPick {
    first_error: Option<String>,
    last: Option<String>,
}

impl ErrorPick {
    pub fn see(&mut self, line: &str) {
        let t = line.trim();
        if t.is_empty() {
            return;
        }
        let short: String = t.chars().take(240).collect();
        if self.first_error.is_none() {
            let lower = t.to_ascii_lowercase();
            if ERROR_WORDS.iter().any(|w| lower.contains(w)) {
                self.first_error = Some(short.clone());
            }
        }
        self.last = Some(short);
    }

    pub fn pick(self, code: Option<i32>) -> String {
        self.first_error
            .or(self.last)
            .unwrap_or_else(|| match code {
                Some(c) => format!("exit code {c}"),
                None => "it stopped without an exit code".into(),
            })
    }
}

/// Removes ANSI escape sequences (colours, titles) that tools like Composer print (pure).
pub fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match it.next() {
            // CSI: ESC [ parameters, then a final byte in @..~
            Some('[') => {
                for n in it.by_ref() {
                    if ('@'..='~').contains(&n) {
                        break;
                    }
                }
            }
            // OSC: ESC ] text, ended by BEL or ESC \
            Some(']') => {
                while let Some(n) = it.next() {
                    if n == '\u{7}' {
                        break;
                    }
                    if n == '\u{1b}' && it.peek() == Some(&'\\') {
                        it.next();
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

struct Log(Option<std::fs::File>);

impl Log {
    /// Appends to `<id>.log`, rolling it over to `<id>.log.1` when it is too big.
    fn open(path: &Path) -> Log {
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = crate::util::fs::rotate_if_large(path, LOG_MAX_BYTES) {
            log::warn!(
                "could not roll over {} ({e}); it keeps growing until the next run",
                path.display()
            );
        }
        Log(std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok())
    }

    fn line(&mut self, text: &str) {
        if let Some(f) = self.0.as_mut() {
            let _ = writeln!(f, "{text}");
        }
    }
}

pub fn format_millis(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{:.1} s", ms as f64 / 1000.0)
    } else {
        format!("{} min {} s", ms / 60_000, ms % 60_000 / 1000)
    }
}

type Outcome = (&'static str, Option<i32>, Option<String>);

fn run_command(
    state: &AppState,
    def: &ScheduleDef,
    command: &str,
    cancel: &AtomicBool,
    timeout: Duration,
    log: &mut Log,
) -> Outcome {
    let cwd = match &def.site {
        Some(site) => match crate::ops::sites::found(state)
            .into_iter()
            .find(|s| &s.name == site)
        {
            Some(f) => f.path,
            None => {
                return (
                    "failed",
                    None,
                    Some(format!("the site {site} no longer exists")),
                )
            }
        },
        None => state.root(),
    };
    if !cwd.is_dir() {
        return (
            "failed",
            None,
            Some(format!("the folder {} does not exist", cwd.display())),
        );
    }
    let (path, _) = crate::ops::sites::stack_path(state, &cwd);
    let mut c = std::process::Command::new(crate::util::win::system_dir().join("cmd.exe"));
    c.raw_arg(format!("/d /s /c \"{command}\""))
        .current_dir(&cwd)
        .env("PATH", path);
    let mut pick = ErrorPick::default();
    match crate::util::stream::run(&mut c, timeout, cancel, &mut |l| {
        let l = strip_ansi(&l);
        log.line(&l);
        pick.see(&l);
    }) {
        Err(e) => ("failed", None, Some(format!("could not start it: {e}"))),
        Ok(o) if o.cancelled => (
            "cancelled",
            o.code,
            Some("stopped before it finished".into()),
        ),
        Ok(o) if o.timed_out => (
            "timeout",
            None,
            Some(format!(
                "still running after {} s, so it was stopped",
                timeout.as_secs()
            )),
        ),
        Ok(o) if o.success() => ("ok", o.code, None),
        Ok(o) => ("failed", o.code, Some(pick.pick(o.code))),
    }
}

fn run_action(
    state: &AppState,
    def: &ScheduleDef,
    action: &str,
    inputs: &std::collections::BTreeMap<String, String>,
    start: &Start,
    timeout: Duration,
    log: &mut Log,
) -> Outcome {
    let run_id = format!("schedule-{}-{}", def.id, start.started);
    let done = Arc::new(AtomicBool::new(false));
    let timed_out = Arc::new(AtomicBool::new(false));
    // the action runner has its own cancel by run id: a watcher maps ours and the timeout to it
    let watcher = {
        let (done, timed_out, cancel, run_id) = (
            done.clone(),
            timed_out.clone(),
            start.cancel.clone(),
            run_id.clone(),
        );
        std::thread::spawn(move || {
            let t0 = Instant::now();
            while !done.load(Ordering::SeqCst) {
                if t0.elapsed() > timeout {
                    timed_out.store(true, Ordering::SeqCst);
                }
                if timed_out.load(Ordering::SeqCst) || cancel.load(Ordering::SeqCst) {
                    crate::actions::run::cancel(&run_id);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        })
    };
    let given: HashMap<String, String> = inputs.clone().into_iter().collect();
    let target = crate::actions::run::Target {
        site: def.site.clone(),
        service: def.service.clone(),
    };
    let result = crate::actions::run::run(state, action, &target, &given, &run_id, &|_| {});
    done.store(true, Ordering::SeqCst);
    let _ = watcher.join();
    match result {
        Err(e) => ("failed", None, Some(e.to_string())),
        Ok(rep) => {
            if let Ok(text) = std::fs::read_to_string(&rep.log) {
                for l in text.lines() {
                    log.line(&strip_ansi(l));
                }
            }
            let first_failed = rep
                .steps
                .iter()
                .find(|s| s.status == "failed")
                .map(|s| format!("{}: {}", s.title, s.reason.clone().unwrap_or_default()));
            if rep.ok {
                ("ok", Some(0), None)
            } else if timed_out.load(Ordering::SeqCst) {
                (
                    "timeout",
                    None,
                    Some(format!(
                        "still running after {} s, so it was stopped",
                        timeout.as_secs()
                    )),
                )
            } else if rep.cancelled {
                ("cancelled", None, Some("stopped before it finished".into()))
            } else {
                ("failed", None, first_failed)
            }
        }
    }
}

fn run_db_backups(state: &AppState, start: &Start, timeout: Duration, log: &mut Log) -> Outcome {
    let r = crate::ops::databases::auto_backup(state, &start.cancel, Instant::now() + timeout);
    for l in &r.lines {
        log.line(l);
    }
    if r.cancelled {
        ("cancelled", None, Some("stopped before it finished".into()))
    } else if let Some(e) = r.error {
        ("failed", None, Some(e))
    } else {
        ("ok", Some(0), None)
    }
}

/// Runs one schedule to the end, appending its output to the schedule's log.
pub fn execute(state: &AppState, start: &Start, timeout: Duration, zone: &dyn Zone) -> RunRecord {
    let def = &start.def;
    let mut log = Log::open(&super::log_path(state, &def.id));
    log.line(&format!(
        "==> {} {} ({})",
        format_local(start.started.div_euclid(1000), zone),
        def.label,
        start.trigger.as_str()
    ));
    let t0 = Instant::now();
    let (outcome, code, error) = match &def.run {
        RunWhat::Command { command } => {
            run_command(state, def, command, &start.cancel, timeout, &mut log)
        }
        RunWhat::Action { action, inputs } => {
            run_action(state, def, action, inputs, start, timeout, &mut log)
        }
        RunWhat::DbBackups => run_db_backups(state, start, timeout, &mut log),
    };
    let millis = t0.elapsed().as_millis() as u64;
    log.line(&format!(
        "<== {outcome} in {}{}",
        format_millis(millis),
        error.as_ref().map(|e| format!(": {e}")).unwrap_or_default()
    ));
    log.line("");
    RunRecord {
        started: start.started,
        millis,
        outcome: outcome.into(),
        code,
        error,
        trigger: start.trigger.as_str().into(),
    }
}

// ---- the app side ------------------------------------------------------------------------------

fn alert(app: &AppHandle, state: &AppState, def: &ScheduleDef, rec: &RunRecord, failing: bool) {
    use tauri_plugin_notification::NotificationExt;
    let message = if failing {
        format!(
            "{} failed: {}",
            def.label,
            rec.error.clone().unwrap_or_else(|| rec.outcome.clone())
        )
    } else {
        format!("{} works again", def.label)
    };
    let _ = app.emit(
        "schedules://alert",
        ScheduleAlert {
            id: def.id.clone(),
            label: def.label.clone(),
            ok: !failing,
            message: message.clone(),
        },
    );
    let hidden = app
        .get_webview_window("main")
        .is_none_or(|w| !w.is_visible().unwrap_or(false) || w.is_minimized().unwrap_or(false));
    if failing && hidden && state.cfg().prefs.notify_crash {
        let _ = app
            .notification()
            .builder()
            .title(format!("{} failed", def.label))
            .body(
                rec.error
                    .clone()
                    .unwrap_or_else(|| "Open Pilotlight to see its log.".into()),
            )
            .show();
    }
}

/// Runs `start` on its own thread and reports the result.
pub fn launch(app: &AppHandle, start: Start) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name(format!("pilotlight-schedule-{}", start.def.id))
        .spawn(move || {
            let state = app.state::<AppState>();
            let _ = app.emit("schedules://changed", ());
            let zone = LocalZone;
            let timeout = super::timeout_of(&start.def, start.started.div_euclid(1000), &zone);
            let rec = execute(
                &state,
                &start,
                Duration::from_secs(u64::from(timeout)),
                &zone,
            );
            let change = state.scheduler.finish(&start.def.id, rec.clone());
            if rec.trigger != "schedule" || rec.millis >= 1000 || change.is_some() {
                // short every-second runs would flood the history file: those wait for the flush
                state.scheduler.flush(&super::dir(&state));
            }
            let _ = app.emit("schedules://changed", ());
            if let Some(failing) = change {
                alert(&app, &state, &start.def, &rec, failing);
            }
        });
    if let Err(e) = spawned {
        log::error!("cannot start a schedule run: {e}");
    }
}

/// How often the scheduler looks at the disk again to see whether the stack folder is valid.
const ROOT_RECHECK: Duration = Duration::from_secs(5);

/// [`crate::config::validate_root`] for the scheduler's tick, which would otherwise hit the disk
/// five times a second: checked again after [`ROOT_RECHECK`], or at once when the root changes.
#[derive(Default)]
struct RootCheck {
    last: Option<(PathBuf, bool, Instant)>,
}

impl RootCheck {
    fn valid(&mut self, root: &Path, now: Instant) -> bool {
        self.valid_with(root, now, crate::config::validate_root)
    }

    fn valid_with(&mut self, root: &Path, now: Instant, check: impl Fn(&Path) -> bool) -> bool {
        if let Some((p, ok, at)) = &self.last {
            if p == root && now.duration_since(*at) < ROOT_RECHECK {
                return *ok;
            }
        }
        let ok = check(root);
        self.last = Some((root.to_path_buf(), ok, now));
        ok
    }
}

/// The scheduler thread: plans every 200 ms and launches what is due.
pub fn spawn(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("pilotlight-scheduler".into())
        .spawn(move || {
            let zone = LocalZone;
            let mut flushed = Instant::now();
            let mut root_ok = RootCheck::default();
            loop {
                std::thread::sleep(TICK);
                let state = app.state::<AppState>();
                if state.scheduler.stopping() {
                    break;
                }
                let dir = super::dir(&state);
                // clone only the schedules, and nothing at all when there are none
                let defs = state.with_cfg(|c| {
                    (!c.schedules.is_empty()).then(|| (c.schedules.clone(), c.root_path()))
                });
                if let Some((defs, root)) = defs {
                    if root_ok.valid(&root, Instant::now()) {
                        for s in state.scheduler.plan(
                            &defs,
                            crate::util::fs::now_ms() as i64,
                            &zone,
                            &dir,
                        ) {
                            launch(&app, s);
                        }
                    }
                }
                if flushed.elapsed() >= FLUSH_EVERY {
                    state.scheduler.flush(&dir);
                    flushed = Instant::now();
                }
            }
        });
    if let Err(e) = spawned {
        log::error!("cannot start the scheduler thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::super::cron::Fixed;
    use super::super::When;
    use super::*;

    fn def(id: &str, when: When) -> ScheduleDef {
        ScheduleDef {
            id: id.into(),
            label: id.into(),
            site: None,
            service: None,
            run: RunWhat::Command {
                command: "echo hi".into(),
            },
            when,
            paused: false,
            timeout_secs: None,
            catch_up: false,
        }
    }

    fn rec(started: i64, outcome: &str) -> RunRecord {
        RunRecord {
            started,
            millis: 5,
            outcome: outcome.into(),
            code: Some(0),
            error: None,
            trigger: "schedule".into(),
        }
    }

    const MIN: i64 = 60_000;

    #[test]
    fn the_root_check_hits_the_disk_only_after_a_while_or_a_new_root() {
        let calls = std::cell::Cell::new(0);
        let check = |_: &Path| {
            calls.set(calls.get() + 1);
            true
        };
        let mut rc = RootCheck::default();
        let t0 = Instant::now();
        let a = Path::new(r"C:\stack-a");
        assert!(rc.valid_with(a, t0, check));
        assert!(rc.valid_with(a, t0 + Duration::from_secs(1), check));
        assert_eq!(calls.get(), 1, "a second tick soon after reuses the answer");
        rc.valid_with(Path::new(r"C:\stack-b"), t0 + Duration::from_secs(2), check);
        assert_eq!(calls.get(), 2, "a new root is checked at once");
        rc.valid_with(Path::new(r"C:\stack-b"), t0 + Duration::from_secs(8), check);
        assert_eq!(calls.get(), 3, "and again once ROOT_RECHECK has passed");
    }

    #[test]
    fn runs_when_due_and_skips_while_the_previous_run_goes() {
        let dir = tempfile::tempdir().unwrap();
        let s = Scheduler::new(0);
        let d = [def("a", When::Every { seconds: 60 })];
        let z = Fixed(0);
        let t = 1_000 * MIN + 30_000; // half a minute past
        assert!(s.plan(&d, t, &z, dir.path()).is_empty(), "nothing due yet");
        assert_eq!(s.snapshot(dir.path(), "a").next_due, Some(1_001 * MIN));
        let started = s.plan(&d, 1_001 * MIN + 150, &z, dir.path());
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].trigger, Trigger::Schedule);
        assert_eq!(
            s.snapshot(dir.path(), "a").running_since,
            Some(1_001 * MIN + 150)
        );
        // still running a minute later: skipped
        assert!(s.plan(&d, 1_002 * MIN + 100, &z, dir.path()).is_empty());
        assert_eq!(s.snapshot(dir.path(), "a").skipped, 1);
        assert_eq!(
            s.finish("a", rec(1_001 * MIN, "ok")),
            None,
            "ok after ok is no news"
        );
        assert_eq!(s.plan(&d, 1_003 * MIN + 100, &z, dir.path()).len(), 1);
    }

    #[test]
    fn a_late_run_is_missed_not_replayed() {
        let dir = tempfile::tempdir().unwrap();
        let s = Scheduler::new(0);
        let z = Fixed(0);
        let mut d = [def("a", When::Every { seconds: 60 })];
        assert!(s.plan(&d, 1_000 * MIN + 1, &z, dir.path()).is_empty());
        // the PC slept for an hour
        assert!(
            s.plan(&d, 1_060 * MIN + 30_000, &z, dir.path()).is_empty(),
            "missed, not run"
        );
        assert_eq!(
            s.snapshot(dir.path(), "a").next_due,
            Some(1_061 * MIN),
            "and no backlog"
        );
        // with catch-up it runs once
        d[0].catch_up = true;
        assert!(s.plan(&d, 1_061 * MIN - 1, &z, dir.path()).is_empty());
        let r = s.plan(&d, 1_200 * MIN, &z, dir.path());
        assert_eq!((r.len(), r[0].trigger), (1, Trigger::CatchUp));
    }

    #[test]
    fn catch_up_after_pilotlight_was_closed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            history_path(dir.path(), "daily"),
            serde_json::to_string(&[rec(0, "ok")]).unwrap(),
        )
        .unwrap();
        let z = Fixed(0);
        let mut d = [def(
            "daily",
            When::Cron {
                expr: "0 3 * * *".into(),
            },
        )];
        d[0].catch_up = true;
        let now = 3 * 86_400_000; // three days later
        let s = Scheduler::new(now);
        assert!(
            s.plan(&d, now, &z, dir.path()).is_empty(),
            "waits for services to start"
        );
        let r = s.plan(&d, now + CATCH_UP_DELAY_MS, &z, dir.path());
        assert_eq!((r.len(), r[0].trigger), (1, Trigger::CatchUp));
        // without catch-up nothing happens until the next 03:00
        let s = Scheduler::new(now);
        d[0].catch_up = false;
        assert!(s
            .plan(&d, now + CATCH_UP_DELAY_MS, &z, dir.path())
            .is_empty());
    }

    #[test]
    fn notifications_only_on_change_and_history_is_capped_and_saved() {
        let dir = tempfile::tempdir().unwrap();
        let s = Scheduler::new(0);
        let d = def("a", When::Every { seconds: 1 });
        let go = |s: &Scheduler| drop(s.begin_manual(&d, 0, dir.path()).unwrap());
        go(&s);
        assert!(
            s.begin_manual(&d, 0, dir.path()).is_err(),
            "busy while running"
        );
        assert_eq!(s.finish("a", rec(1, "failed")), Some(true), "ok -> failing");
        go(&s);
        assert_eq!(
            s.finish("a", rec(2, "failed")),
            None,
            "still failing: quiet"
        );
        go(&s);
        assert_eq!(
            s.finish("a", rec(3, "cancelled")),
            None,
            "cancelled does not count"
        );
        go(&s);
        assert_eq!(s.finish("a", rec(4, "ok")), Some(false), "failing -> ok");
        for i in 5..80 {
            go(&s);
            s.finish("a", rec(i, "ok"));
        }
        let h = s.history(dir.path(), "a");
        assert_eq!(
            (h.len(), h[0].started),
            (HISTORY, 79),
            "newest first, capped"
        );
        s.flush(dir.path());
        let again = Scheduler::new(0);
        assert_eq!(
            again.history(dir.path(), "a").len(),
            HISTORY,
            "survives a restart"
        );
    }

    #[test]
    fn edits_and_pauses_replan() {
        let dir = tempfile::tempdir().unwrap();
        let s = Scheduler::new(0);
        let z = Fixed(0);
        let mut d = [def("a", When::Every { seconds: 3600 })];
        s.plan(&d, 1, &z, dir.path());
        assert_eq!(s.snapshot(dir.path(), "a").next_due, Some(3_600_000));
        d[0].when = When::Every { seconds: 60 };
        s.plan(&d, 2, &z, dir.path());
        assert_eq!(s.snapshot(dir.path(), "a").next_due, Some(60_000));
        d[0].paused = true;
        s.plan(&d, 3, &z, dir.path());
        assert_eq!(s.snapshot(dir.path(), "a").next_due, None);
        assert!(s.plan(&d, 120_000, &z, dir.path()).is_empty());
        // removed from pilotlight.json: forgotten
        s.plan(&[], 4, &z, dir.path());
        assert!(s.lock().is_empty());
    }

    /// `PILOTLIGHT_LIVE_SERVE=<a live_serve folder>`: an every-second schedule runs the scratch
    /// stack's real PHP through the planner for a few seconds. Starts no services.
    #[test]
    #[ignore]
    fn live_schedule() {
        use crate::config::{AppPaths, PilotlightJson};
        let Some(root) = std::env::var_os("PILOTLIGHT_LIVE_SERVE").map(PathBuf::from) else {
            panic!("set PILOTLIGHT_LIVE_SERVE")
        };
        let php = std::fs::read_dir(root.join("bin").join("php"))
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .max()
            .expect("PHP in the scratch stack");
        let home = tempfile::tempdir().unwrap();
        let mut cfg = PilotlightJson {
            root: root.to_string_lossy().into_owned(),
            ..Default::default()
        };
        cfg.versions.insert("php".into(), php);
        let state = Arc::new(AppState::new(
            AppPaths::from_home(home.path().to_path_buf(), false),
            cfg,
        ));
        let mut d = def("php", When::Every { seconds: 1 });
        d.run = RunWhat::Command {
            command: "php -r \"echo 'PHP says ', PHP_VERSION;\"".into(),
        };
        let dir = super::super::dir(&state);
        let zone = LocalZone;
        let t0 = Instant::now();
        let mut workers = Vec::new();
        while t0.elapsed() < Duration::from_millis(3500) {
            for s in state.scheduler.plan(
                std::slice::from_ref(&d),
                crate::util::fs::now_ms() as i64,
                &zone,
                &dir,
            ) {
                let st = state.clone();
                workers.push(std::thread::spawn(move || {
                    let rec = execute(&st, &s, Duration::from_secs(20), &LocalZone);
                    st.scheduler.finish(&s.def.id, rec);
                }));
            }
            std::thread::sleep(TICK);
        }
        for w in workers {
            w.join().unwrap();
        }
        let h = state.scheduler.history(&dir, "php");
        assert!(h.len() >= 3, "{h:?}");
        assert!(h.iter().all(|r| r.ok()), "{h:?}");
        let log = std::fs::read_to_string(super::super::log_path(&state, "php")).unwrap();
        assert!(log.contains("PHP says 8."), "{log}");
    }

    #[test]
    fn strips_colour_codes() {
        assert_eq!(
            strip_ansi("\u{1b}[32mComposer\u{1b}[39m version \u{1b}[33m2.11.2\u{1b}[39m"),
            "Composer version 2.11.2"
        );
        assert_eq!(
            strip_ansi("\u{1b}]0;title\u{7}plain \u{1b}[1;31mred\u{1b}[0m"),
            "plain red"
        );
        assert_eq!(strip_ansi("no codes"), "no codes");
    }

    #[test]
    fn picks_the_line_that_explains_a_failure() {
        let mut p = ErrorPick::default();
        for l in [
            "Starting",
            "  ",
            "PHP Fatal error: oops in x.php",
            "Error: second",
            "done",
        ] {
            p.see(l);
        }
        assert_eq!(p.pick(Some(1)), "PHP Fatal error: oops in x.php");
        let mut p = ErrorPick::default();
        p.see("all fine");
        p.see("last words");
        assert_eq!(p.pick(Some(2)), "last words");
        assert_eq!(ErrorPick::default().pick(Some(3)), "exit code 3");
    }

    #[test]
    fn executes_a_command_in_the_root_with_a_log_and_a_timeout() {
        use crate::config::{AppPaths, PilotlightJson};
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("bin")).unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        let state = AppState::new(
            paths,
            PilotlightJson {
                root: root.path().to_string_lossy().into_owned(),
                ..Default::default()
            },
        );
        let z = Fixed(0);
        let mut d = def("echo", When::Every { seconds: 60 });
        d.run = RunWhat::Command {
            command: "echo hello from %CD%& exit 0".into(),
        };
        let start = state
            .scheduler
            .begin_manual(&d, 0, &super::super::dir(&state))
            .unwrap();
        let r = execute(&state, &start, Duration::from_secs(20), &z);
        assert_eq!((r.outcome.as_str(), r.trigger.as_str()), ("ok", "manual"));
        let log = std::fs::read_to_string(super::super::log_path(&state, "echo")).unwrap();
        assert!(
            log.contains("==> 1970-01-01 00:00:00 echo (manual)"),
            "{log}"
        );
        assert!(
            log.to_ascii_lowercase()
                .contains(&format!("hello from {}", root.path().display()).to_ascii_lowercase()),
            "{log}"
        );

        d.run = RunWhat::Command {
            command: "echo Something failed here& exit 4".into(),
        };
        let r = execute(
            &state,
            &Start {
                def: d.clone(),
                trigger: Trigger::Schedule,
                cancel: Arc::new(AtomicBool::new(false)),
                started: 0,
            },
            Duration::from_secs(20),
            &z,
        );
        assert_eq!(
            (r.outcome.as_str(), r.code, r.error.as_deref()),
            ("failed", Some(4), Some("Something failed here"))
        );

        d.run = RunWhat::Command {
            command: "ping -n 30 127.0.0.1".into(),
        };
        let t0 = Instant::now();
        let r = execute(
            &state,
            &Start {
                def: d.clone(),
                trigger: Trigger::Schedule,
                cancel: Arc::new(AtomicBool::new(false)),
                started: 0,
            },
            Duration::from_millis(600),
            &z,
        );
        assert_eq!(r.outcome, "timeout");
        assert!(t0.elapsed() < Duration::from_secs(10));

        d.site = Some("gone".into());
        let r = execute(
            &state,
            &Start {
                def: d,
                trigger: Trigger::Schedule,
                cancel: Arc::new(AtomicBool::new(false)),
                started: 0,
            },
            Duration::from_secs(5),
            &z,
        );
        assert_eq!(r.error.as_deref(), Some("the site gone no longer exists"));
    }
}
