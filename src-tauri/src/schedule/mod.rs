//! Schedules: Pilotlight's own cron (replaces Laragon's Cronical).
//!
//! A schedule is what + when + where, kept in pilotlight.json under `schedules`:
//! - **what**: a command line (run like a site process: in the site folder, else the stack root,
//!   with the site's PHP and the stack tools first on PATH), or an Action by id with its inputs;
//! - **when**: every N seconds, or a cron expression ([`cron`]); daily and weekly are cron
//!   expressions the editor builds;
//! - **where**: a site, a service (for service actions) or neither.
//!
//! The runner ([`runner`]) is one thread aligned to the wall clock. It never replays a backlog
//! (PC asleep, Pilotlight closed); a schedule may ask to run once when a run was missed. A run that is
//! still going when the next one is due makes that one skip. Runs are kept (the last 50) with a
//! rolling log per schedule, and a failure is announced only when the state changes.

pub mod cron;
pub mod cronical;
pub mod runner;

use std::collections::BTreeMap;
use std::path::PathBuf;
use ts_rs::TS;

use serde::{Deserialize, Serialize};

use crate::error::{CmdError, CmdResult};
use crate::state::AppState;
use crate::types::{LogSource, ScheduleInfo, SchedulePreset, SchedulesState, WhenPreview};
use cron::{Cron, Zone};

/// Longest timeout a run may have.
pub const MAX_TIMEOUT_SECS: u32 = 3600;
/// Shortest default timeout (an every-second job still gets a minute).
pub const MIN_DEFAULT_TIMEOUT_SECS: u32 = 60;
/// Longest "every N seconds" interval: a week.
pub const MAX_EVERY_SECS: u32 = 7 * 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleDef {
    /// Empty when the editor sends a new one.
    #[serde(default)]
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    /// For service actions (the database backup).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    pub run: RunWhat,
    pub when: When,
    #[serde(default)]
    pub paused: bool,
    /// `None`: the interval, at least a minute, at most an hour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u32>,
    /// When a run was missed (PC asleep, Pilotlight closed), run once as soon as Pilotlight can.
    #[serde(default)]
    pub catch_up: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RunWhat {
    Command {
        command: String,
    },
    Action {
        action: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        inputs: BTreeMap<String, String>,
    },
    /// Pilotlight's own: a dump of every user database, kept when it changed, with the old ones
    /// pruned (`ops::databases::auto_backup`). At most one, with id [`DB_BACKUPS_ID`].
    DbBackups,
}

/// The id of the automatic database backups schedule.
pub const DB_BACKUPS_ID: &str = "db-backups";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum When {
    Every { seconds: u32 },
    Cron { expr: String },
}

/// The machine's local clock, from Windows' time zone rules (DST included, per year).
pub struct LocalZone;

impl Zone for LocalZone {
    fn offset(&self, utc: i64) -> i64 {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::Time::{
            GetDynamicTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx,
        };
        let c = cron::Civil::of(utc);
        let Ok(year) = u16::try_from(c.year) else {
            return 0;
        };
        let st = SYSTEMTIME {
            wYear: year,
            wMonth: c.month as u16,
            wDayOfWeek: 0,
            wDay: c.day as u16,
            wHour: c.hour as u16,
            wMinute: c.minute as u16,
            wSecond: c.second as u16,
            wMilliseconds: 0,
        };
        // SAFETY: both calls fill the zeroed plain-data structs they are given; results checked.
        unsafe {
            let mut tz = std::mem::zeroed();
            if GetDynamicTimeZoneInformation(&mut tz) == u32::MAX {
                return 0;
            }
            let mut out: SYSTEMTIME = std::mem::zeroed();
            if SystemTimeToTzSpecificLocalTimeEx(&tz, &st, &mut out) == 0 {
                return 0;
            }
            let local = cron::Civil {
                year: i64::from(out.wYear),
                month: out.wMonth.into(),
                day: out.wDay.into(),
                hour: out.wHour.into(),
                minute: out.wMinute.into(),
                second: out.wSecond.into(),
            };
            local.to_local() - utc
        }
    }
}

/// Unix seconds now.
pub fn now_secs() -> i64 {
    (crate::util::fs::now_ms() / 1000) as i64
}

/// `2026-11-17 14:05:00` local.
pub fn format_local(utc: i64, zone: &dyn Zone) -> String {
    let c = cron::Civil::of(utc + zone.offset(utc));
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        c.year, c.month, c.day, c.hour, c.minute, c.second
    )
}

/// Checks a `when` (pure).
pub fn check_when(when: &When) -> Result<(), String> {
    match when {
        When::Every { seconds } if *seconds == 0 => {
            Err("the interval must be at least 1 second".into())
        }
        When::Every { seconds } if *seconds > MAX_EVERY_SECS => {
            Err("the longest interval is a week: use a cron expression for longer".into())
        }
        When::Every { .. } => Ok(()),
        When::Cron { expr } => Cron::parse(expr).map(|_| ()),
    }
}

/// The next run strictly after `after` (Unix seconds).
pub fn next_run(when: &When, after: i64, zone: &dyn Zone) -> Option<i64> {
    match when {
        When::Every { seconds } => Some(cron::next_every(*seconds, after, zone)),
        When::Cron { expr } => Cron::parse(expr).ok()?.next(after, zone),
    }
}

/// The next `n` runs after `after`.
pub fn next_runs(when: &When, after: i64, n: usize, zone: &dyn Zone) -> Vec<i64> {
    let mut out = Vec::with_capacity(n);
    let mut t = after;
    while out.len() < n {
        match next_run(when, t, zone) {
            Some(x) => {
                out.push(x);
                t = x;
            }
            None => break,
        }
    }
    out
}

fn plural(n: u32, one: &str) -> String {
    if n == 1 {
        format!("Every {one}")
    } else {
        format!("Every {n} {one}s")
    }
}

/// "Every 5 minutes", "Daily at 03:00", "Cron 0 2 1 1 *" (pure).
pub fn describe(when: &When) -> String {
    match when {
        When::Every { seconds: s } if *s % 3600 == 0 => plural(s / 3600, "hour"),
        When::Every { seconds: s } if *s % 60 == 0 => plural(s / 60, "minute"),
        When::Every { seconds: s } => plural(*s, "second"),
        When::Cron { expr } => {
            Cron::describe(expr).unwrap_or_else(|| format!("Cron {}", expr.trim()))
        }
    }
}

/// The interval, at least a minute and at most an hour.
pub fn default_timeout(when: &When, now: i64, zone: &dyn Zone) -> u32 {
    let gap = match when {
        When::Every { seconds } => i64::from(*seconds),
        When::Cron { .. } => match next_runs(when, now, 2, zone)[..] {
            [a, b] => b - a,
            _ => i64::from(MAX_TIMEOUT_SECS),
        },
    };
    gap.clamp(
        i64::from(MIN_DEFAULT_TIMEOUT_SECS),
        i64::from(MAX_TIMEOUT_SECS),
    ) as u32
}

pub fn timeout_of(def: &ScheduleDef, now: i64, zone: &dyn Zone) -> u32 {
    def.timeout_secs
        .unwrap_or_else(|| default_timeout(&def.when, now, zone))
}

/// The editor's live preview.
pub fn preview(when: &When) -> WhenPreview {
    let zone = LocalZone;
    let now = now_secs();
    match check_when(when) {
        Ok(()) => WhenPreview {
            description: describe(when),
            next_runs: next_runs(when, now, 3, &zone)
                .into_iter()
                .map(|s| s * 1000)
                .collect(),
            error: None,
            default_timeout_secs: default_timeout(when, now, &zone),
        },
        Err(e) => WhenPreview {
            description: String::new(),
            next_runs: Vec::new(),
            error: Some(e),
            default_timeout_secs: MIN_DEFAULT_TIMEOUT_SECS,
        },
    }
}

// ---- files ---------------------------------------------------------------------------------------

pub fn dir(state: &AppState) -> PathBuf {
    state.paths.logs.join("schedules")
}

pub fn log_path(state: &AppState, id: &str) -> PathBuf {
    dir(state).join(format!("{id}.log"))
}

pub fn log_source(state: &AppState, def: &ScheduleDef) -> LogSource {
    LogSource {
        id: format!("sched:{}", def.id),
        label: format!("{} (schedule)", def.label),
        path: log_path(state, &def.id).to_string_lossy().into_owned(),
    }
}

/// Every schedule log (for `read_log`).
pub fn log_sources(state: &AppState) -> Vec<LogSource> {
    state
        .cfg()
        .schedules
        .iter()
        .map(|d| log_source(state, d))
        .collect()
}

// ---- checks ----------------------------------------------------------------------------------------

/// A short id unique among `taken` (pure).
pub fn new_id(label: &str, taken: &[ScheduleDef]) -> String {
    let base: String = label
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .take(6)
        .collect::<Vec<_>>()
        .join("-");
    let base = if base.is_empty() {
        "schedule".to_string()
    } else {
        base.chars()
            .take(40)
            .collect::<String>()
            .trim_end_matches('-')
            .to_string()
    };
    let mut id = base.clone();
    let mut n = 2;
    while id == DB_BACKUPS_ID || taken.iter().any(|d| d.id == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// What it runs, in words (pure apart from the action label lookup).
fn what(state: &AppState, def: &ScheduleDef) -> String {
    match &def.run {
        RunWhat::Command { command } => command.clone(),
        RunWhat::Action { action, .. } => {
            let label = crate::actions::store::get(&state.paths.actions, action)
                .map(|d| d.label)
                .unwrap_or_else(|_| action.clone());
            format!("{label} (action)")
        }
        RunWhat::DbBackups => format!(
            "Dump each user database, keeping the newest {} per database",
            state.cfg().prefs.db_backup_keep.max(1)
        ),
    }
}

fn place(state: &AppState, def: &ScheduleDef) -> String {
    if let Some(site) = &def.site {
        return crate::ops::sites::found(state)
            .into_iter()
            .find(|s| &s.name == site)
            .map(|s| s.domain)
            .unwrap_or_else(|| site.clone());
    }
    if let Some(svc) = &def.service {
        return state
            .entries()
            .into_iter()
            .find(|e| &e.info.name == svc)
            .map(|e| e.info.label)
            .unwrap_or_else(|| svc.clone());
    }
    "Pilotlight".into()
}

/// Why it cannot run now, if it cannot.
pub fn problem(state: &AppState, def: &ScheduleDef) -> Option<String> {
    if let Some(site) = &def.site {
        if !crate::ops::sites::found(state)
            .iter()
            .any(|s| &s.name == site)
        {
            return Some(format!("the site {site} no longer exists"));
        }
    }
    if let RunWhat::Action { action, inputs } = &def.run {
        let target = crate::actions::run::Target {
            site: def.site.clone(),
            service: def.service.clone(),
        };
        let d = match crate::actions::store::get(&state.paths.actions, action) {
            Ok(d) => d,
            Err(_) => return Some(format!("the action {action} no longer exists")),
        };
        if !crate::actions::run::applies(&d, &target) {
            return Some(format!(
                "{} cannot run {}",
                d.label,
                if def.site.is_some() {
                    "on a site"
                } else if def.service.is_some() {
                    "on that service"
                } else {
                    "without a site"
                }
            ));
        }
        let given: std::collections::HashMap<String, String> = inputs.clone().into_iter().collect();
        if let Err(e) = crate::actions::run::check_inputs(&d, &given) {
            return Some(e);
        }
    }
    if matches!(def.run, RunWhat::DbBackups) && crate::ops::mysql::client(state).is_none() {
        return Some("no MySQL is installed".into());
    }
    check_when(&def.when).err()
}

/// Checks and tidies a definition before it is saved.
fn normalise(state: &AppState, mut def: ScheduleDef) -> CmdResult<ScheduleDef> {
    if def.id == DB_BACKUPS_ID && !matches!(def.run, RunWhat::DbBackups) {
        return Err(CmdError::invalid(
            "the database backups schedule always runs the backups",
        ));
    }
    def.label = def.label.trim().to_string();
    def.site = def.site.filter(|s| !s.trim().is_empty());
    def.service = def.service.filter(|s| !s.trim().is_empty());
    match &mut def.run {
        RunWhat::Command { command } => {
            *command = command.trim().to_string();
            if command.is_empty() || command.contains(['\r', '\n']) {
                return Err(CmdError::invalid("enter one command line"));
            }
            def.service = None;
        }
        RunWhat::Action { action, inputs } => {
            if crate::actions::store::get(&state.paths.actions, action).is_err() {
                return Err(CmdError::not_found(format!("no action {action}")));
            }
            inputs.retain(|_, v| !v.trim().is_empty());
        }
        RunWhat::DbBackups => {
            if def.id != DB_BACKUPS_ID {
                return Err(CmdError::invalid(
                    "turn automatic backups on from the Databases page",
                ));
            }
            def.site = None;
            def.service = Some(crate::ops::mysql::SERVICE.into());
        }
    }
    if let When::Cron { expr } = &mut def.when {
        *expr = expr.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    check_when(&def.when).map_err(CmdError::invalid)?;
    if let Some(t) = def.timeout_secs {
        if t == 0 || t > MAX_TIMEOUT_SECS {
            return Err(CmdError::invalid(format!(
                "the timeout must be 1 to {MAX_TIMEOUT_SECS} seconds"
            )));
        }
    }
    if let Some(site) = &def.site {
        if !crate::ops::sites::found(state)
            .iter()
            .any(|s| &s.name == site)
        {
            return Err(CmdError::not_found(format!("no site named {site}")));
        }
    }
    if let Some(p) = problem(state, &def) {
        return Err(CmdError::invalid(p));
    }
    if def.label.is_empty() {
        def.label = what(state, &def).chars().take(60).collect();
    }
    Ok(def)
}

fn save_cfg(
    state: &AppState,
    change: impl FnOnce(&mut crate::config::PilotlightJson) -> CmdResult<()>,
) -> CmdResult<()> {
    let mut cfg = state.cfg_mut();
    let before = cfg.schedules.clone();
    change(&mut cfg)?;
    if let Err(e) = crate::config::save(&state.paths, &cfg) {
        cfg.schedules = before;
        return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
    }
    Ok(())
}

/// Adds (empty id) or replaces a schedule; returns its id.
pub fn save(state: &AppState, def: ScheduleDef) -> CmdResult<String> {
    let def = normalise(state, def)?;
    let mut id = def.id.clone();
    save_cfg(state, |cfg| {
        if matches!(def.run, RunWhat::DbBackups)
            && !cfg.schedules.iter().any(|d| d.id == DB_BACKUPS_ID)
        {
            cfg.schedules.push(def);
        } else if id.is_empty() {
            id = new_id(&def.label, &cfg.schedules);
            cfg.schedules.push(ScheduleDef {
                id: id.clone(),
                ..def
            });
        } else {
            let slot = cfg
                .schedules
                .iter_mut()
                .find(|d| d.id == id)
                .ok_or_else(|| CmdError::not_found(format!("no schedule {id}")))?;
            *slot = def;
        }
        Ok(())
    })?;
    Ok(id)
}

pub fn delete(state: &AppState, id: &str) -> CmdResult<()> {
    save_cfg(state, |cfg| {
        let before = cfg.schedules.len();
        cfg.schedules.retain(|d| d.id != id);
        if cfg.schedules.len() == before {
            return Err(CmdError::not_found(format!("no schedule {id}")));
        }
        Ok(())
    })?;
    state.scheduler.forget(id);
    let _ = std::fs::remove_file(runner::history_path(&dir(state), id));
    Ok(())
}

pub fn set_paused(state: &AppState, id: &str, paused: bool) -> CmdResult<()> {
    save_cfg(state, |cfg| {
        let d = cfg
            .schedules
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or_else(|| CmdError::not_found(format!("no schedule {id}")))?;
        d.paused = paused;
        Ok(())
    })
}

/// Turns automatic database backups on: adds the schedule (hourly, catching up a missed run)
/// or resumes it when it was paused. Returns its id.
pub fn enable_db_backups(state: &AppState) -> CmdResult<String> {
    if let Ok(d) = get(state, DB_BACKUPS_ID) {
        if d.paused {
            set_paused(state, DB_BACKUPS_ID, false)?;
        }
        return Ok(d.id);
    }
    save(state, db_backups_def())
}

/// The automatic backups schedule as it is first made (pure).
pub fn db_backups_def() -> ScheduleDef {
    ScheduleDef {
        id: DB_BACKUPS_ID.into(),
        label: "Database backups".into(),
        site: None,
        service: Some(crate::ops::mysql::SERVICE.into()),
        run: RunWhat::DbBackups,
        when: When::Cron {
            expr: "0 * * * *".into(),
        },
        paused: false,
        timeout_secs: None,
        catch_up: true,
    }
}

pub fn get(state: &AppState, id: &str) -> CmdResult<ScheduleDef> {
    state
        .cfg()
        .schedules
        .into_iter()
        .find(|d| d.id == id)
        .ok_or_else(|| CmdError::not_found(format!("no schedule {id}")))
}

// ---- the list ----------------------------------------------------------------------------------------

pub fn info(state: &AppState, def: &ScheduleDef, zone: &dyn Zone, now: i64) -> ScheduleInfo {
    let snap = state.scheduler.snapshot(&dir(state), &def.id);
    let problem = problem(state, def);
    let next_runs = if def.paused || problem.is_some() {
        Vec::new()
    } else {
        let first = snap
            .next_due
            .map(|ms| ms.div_euclid(1000))
            .filter(|s| *s >= now)
            .or_else(|| next_run(&def.when, now, zone));
        first
            .map(|f| {
                std::iter::once(f)
                    .chain(next_runs(&def.when, f, 2, zone))
                    .map(|s| s * 1000)
                    .collect()
            })
            .unwrap_or_default()
    };
    ScheduleInfo {
        def: def.clone(),
        description: describe(&def.when),
        place: place(state, def),
        what: what(state, def),
        next_runs,
        running_since: snap.running_since,
        last: snap.last,
        failing: snap.failing,
        skipped: snap.skipped,
        problem,
        timeout_secs: timeout_of(def, now, zone),
        log: log_source(state, def),
    }
}

pub fn list(state: &AppState) -> SchedulesState {
    let zone = LocalZone;
    let now = now_secs();
    let defs = state.cfg().schedules;
    SchedulesState {
        schedules: defs.iter().map(|d| info(state, d, &zone, now)).collect(),
        cronical: cronical::state(state),
    }
}

// ---- presets -------------------------------------------------------------------------------------------

pub const LARAVEL_SCHEDULE_RUN: &str = "php artisan schedule:run";

/// Schedules offered on a site's Tools panel, each with its preflight.
pub fn presets(state: &AppState, site: &str) -> CmdResult<Vec<SchedulePreset>> {
    let found = crate::ops::sites::found(state)
        .into_iter()
        .find(|s| s.name == site)
        .ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
    let mut out = Vec::new();
    if found.laravel {
        let def = ScheduleDef {
            id: String::new(),
            label: "Laravel scheduler".into(),
            site: Some(site.to_string()),
            service: None,
            run: RunWhat::Command {
                command: LARAVEL_SCHEDULE_RUN.into(),
            },
            when: When::Cron {
                expr: "* * * * *".into(),
            },
            paused: false,
            timeout_secs: None,
            catch_up: false,
        };
        let php = crate::ops::sites::site_php_dir(state, site)
            .or_else(|| {
                state
                    .cfg()
                    .versions
                    .get("php")
                    .map(|v| crate::php::discover::php_root(&state.root()).join(v))
            })
            .filter(|d| d.join("php.exe").is_file());
        let already = state.cfg().schedules.iter().any(|d| {
            d.site.as_deref() == Some(site)
                && matches!(&d.run, RunWhat::Command { command } if command == LARAVEL_SCHEDULE_RUN)
        });
        let reason = if already {
            Some("it is scheduled already".to_string())
        } else if !found.path.join("artisan").is_file() {
            Some("the site has no artisan file".to_string())
        } else if php.is_none() {
            Some("no PHP is chosen: pick one on the PHP page".to_string())
        } else if !found.path.join(".env").is_file() {
            Some("the site has no .env yet (run Set up after cloning)".to_string())
        } else {
            None
        };
        out.push(SchedulePreset {
            id: "laravel-schedule-run".into(),
            label: "Laravel scheduler".into(),
            explain: "Runs php artisan schedule:run every minute, so each run is in the history with its output. The Scheduler process (schedule:work) is one long process instead, and also runs sub-minute tasks.".into(),
            def,
            available: reason.is_none(),
            reason,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cron::Fixed;

    #[test]
    fn describes_intervals() {
        assert_eq!(describe(&When::Every { seconds: 1 }), "Every second");
        assert_eq!(describe(&When::Every { seconds: 10 }), "Every 10 seconds");
        assert_eq!(describe(&When::Every { seconds: 60 }), "Every minute");
        assert_eq!(describe(&When::Every { seconds: 900 }), "Every 15 minutes");
        assert_eq!(describe(&When::Every { seconds: 7200 }), "Every 2 hours");
        assert_eq!(describe(&When::Every { seconds: 90 }), "Every 90 seconds");
        assert_eq!(
            describe(&When::Cron {
                expr: "0 3 * * *".into()
            }),
            "Daily at 03:00"
        );
        assert_eq!(
            describe(&When::Cron {
                expr: "0 2 1 1 *".into()
            }),
            "Cron 0 2 1 1 *"
        );
    }

    #[test]
    fn checks_and_timeouts() {
        assert!(check_when(&When::Every { seconds: 0 }).is_err());
        assert!(check_when(&When::Every {
            seconds: MAX_EVERY_SECS + 1
        })
        .is_err());
        assert!(check_when(&When::Cron {
            expr: "nope".into()
        })
        .is_err());
        let z = Fixed(0);
        assert_eq!(default_timeout(&When::Every { seconds: 1 }, 0, &z), 60);
        assert_eq!(default_timeout(&When::Every { seconds: 300 }, 0, &z), 300);
        assert_eq!(
            default_timeout(
                &When::Cron {
                    expr: "0 3 * * *".into()
                },
                0,
                &z
            ),
            3600
        );
        assert_eq!(
            next_runs(&When::Every { seconds: 60 }, 30, 3, &z),
            [60, 120, 180]
        );
    }

    #[test]
    fn ids_are_slugs_and_unique() {
        let d = |id: &str| ScheduleDef {
            id: id.into(),
            label: String::new(),
            site: None,
            service: None,
            run: RunWhat::Command {
                command: "x".into(),
            },
            when: When::Every { seconds: 1 },
            paused: false,
            timeout_secs: None,
            catch_up: false,
        };
        assert_eq!(new_id("Laravel scheduler", &[]), "laravel-scheduler");
        assert_eq!(
            new_id("Laravel scheduler", &[d("laravel-scheduler")]),
            "laravel-scheduler-2"
        );
        assert_eq!(new_id("!!", &[]), "schedule");
    }

    #[test]
    fn the_local_zone_answers_a_sane_offset() {
        let o = LocalZone.offset(now_secs());
        assert!(o.abs() <= 14 * 3600 && o % 900 == 0, "{o}");
    }

    #[test]
    fn save_checks_presets_list_and_delete() {
        use crate::config::{AppPaths, PilotlightJson};
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let site = root.path().join("www").join("demo");
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(site.join("artisan"), "<?php").unwrap();
        std::fs::write(
            site.join("composer.json"),
            r#"{"require":{"laravel/framework":"^12.0"}}"#,
        )
        .unwrap();
        let php = root.path().join("bin").join("php").join("php-8.4.0");
        std::fs::create_dir_all(&php).unwrap();
        std::fs::write(php.join("php.exe"), "").unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        let mut cfg = PilotlightJson {
            root: root.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        cfg.versions.insert("php".into(), "php-8.4.0".into());
        let state = AppState::new(paths, cfg);

        let p = presets(&state, "demo").unwrap();
        assert_eq!(p.len(), 1, "a Laravel site gets the scheduler preset");
        assert_eq!(
            p[0].reason.as_deref(),
            Some("the site has no .env yet (run Set up after cloning)")
        );
        std::fs::write(site.join(".env"), "APP_NAME=x").unwrap();
        let p = presets(&state, "demo").unwrap();
        assert!(p[0].available, "{:?}", p[0].reason);
        let id = save(&state, p[0].def.clone()).unwrap();
        assert_eq!(id, "laravel-scheduler");
        assert_eq!(
            presets(&state, "demo").unwrap()[0].reason.as_deref(),
            Some("it is scheduled already")
        );

        let mut bad = p[0].def.clone();
        bad.when = When::Cron {
            expr: "61 * * * *".into(),
        };
        assert!(save(&state, bad.clone()).is_err());
        bad.when = When::Every { seconds: 5 };
        bad.run = RunWhat::Command {
            command: "a\nb".into(),
        };
        assert!(save(&state, bad.clone()).is_err(), "one line");
        bad.run = RunWhat::Action {
            action: "mysql-backup".into(),
            inputs: BTreeMap::new(),
        };
        assert!(save(&state, bad.clone())
            .unwrap_err()
            .to_string()
            .contains("cannot run on a site"));
        bad.site = None;
        bad.service = Some("mysql".into());
        bad.label = String::new();
        let backup = save(&state, bad).unwrap();
        assert_eq!(
            backup, "back-up-all-databases-action",
            "label from the action"
        );

        let l = list(&state);
        assert_eq!(l.schedules.len(), 2);
        assert!(l.cronical.is_none(), "standalone mode");
        let s = &l.schedules[0];
        assert_eq!(
            (s.place.as_str(), s.what.as_str(), s.description.as_str()),
            ("demo.test", LARAVEL_SCHEDULE_RUN, "Every minute")
        );
        assert_eq!(s.next_runs.len(), 3);
        assert_eq!(s.log.id, "sched:laravel-scheduler");

        set_paused(&state, &id, true).unwrap();
        assert!(list(&state).schedules[0].next_runs.is_empty());
        delete(&state, &id).unwrap();
        assert!(delete(&state, &id).is_err());
        assert_eq!(state.cfg().schedules.len(), 1);
        let saved = crate::config::load(&state.paths).unwrap();
        assert_eq!(
            saved.schedules,
            state.cfg().schedules,
            "kept in pilotlight.json"
        );
    }

    #[test]
    fn the_json_shape_is_tagged() {
        let def = ScheduleDef {
            id: "a".into(),
            label: "A".into(),
            site: Some("ally".into()),
            service: None,
            run: RunWhat::Action {
                action: "mysql-backup".into(),
                inputs: BTreeMap::new(),
            },
            when: When::Every { seconds: 3600 },
            paused: false,
            timeout_secs: None,
            catch_up: true,
        };
        let json = serde_json::to_string(&def).unwrap();
        assert_eq!(
            json,
            r#"{"id":"a","label":"A","site":"ally","run":{"kind":"action","action":"mysql-backup"},"when":{"kind":"every","seconds":3600},"paused":false,"catchUp":true}"#
        );
        assert_eq!(serde_json::from_str::<ScheduleDef>(&json).unwrap(), def);
    }
}
