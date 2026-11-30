//! Process supervisor: starts services inside Job Objects, captures their console output,
//! watches health, stops them gracefully when it is safe to, and reports state changes.
//!
//! Lock discipline: the entry map is never held across IO that can block (health probes,
//! waiting for processes, the change callback).

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use std::os::windows::io::AsRawHandle;

use windows_sys::Win32::Foundation::{DuplicateHandle, HANDLE};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, WaitForMultipleObjects, CREATE_NO_WINDOW,
};

use crate::util::win::OwnedHandle;

use crate::error::{CmdError, CmdResult};
use crate::services::health;
use crate::services::job::{spawn_in_job_with, Job};
use crate::services::manifest::{ResolvedService, ResolvedStop, StopAction};
use crate::services::php_pool::PoolMember;
use crate::types::{HealthKind, ServiceState, ServiceStatus};
use crate::util::fs::now_ms;

/// Console logs are rotated (to `<name>.1`) when they exceed this at start.
pub const MAX_CONSOLE_BYTES: u64 = 5 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(250);
/// How long to wait for a job to empty after `TerminateJobObject` before reporting stopped.
const TERMINATE_WAIT: Duration = Duration::from_secs(3);
/// A pool process that fails (non-zero exit) sooner than this after starting counts as a
/// failure. A clean exit (code 0: its request count reached) never does, however soon.
const YOUNG: Duration = Duration::from_secs(3);
/// This many failures in a row and the pool counts as crashed (a missing DLL, a port taken),
/// instead of being restarted forever.
const MAX_FAILURES: u8 = 3;
/// `SYNCHRONIZE` access right (enough to wait on a process).
const SYNCHRONIZE: u32 = 0x0010_0000;
/// Checks in a row an adopted pool process's port may be silent before it counts as gone.
const MAX_MISSES: u8 = 10;
/// How often a pool's watcher looks for exited processes: a process that exits after its
/// request count is back well before Nginx runs out of others.
const POOL_POLL: Duration = Duration::from_millis(100);

pub type ChangeFn = dyn Fn(&[ServiceStatus]) + Send + Sync;
/// Looks up which PID listens on a port (the caller owns the `ports` module).
pub type PortOwner<'a> = &'a dyn Fn(u16) -> Option<u32>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Entry {
    state: ServiceState,
    started_at: Option<u64>,
    last_error: Option<String>,
    child: Option<Child>,
    /// The process Pilotlight launched, or the root of an adopted tree (no `child` then).
    root_pid: Option<u32>,
    job: Option<Arc<Job>>,
    generation: u64,
    console_log: PathBuf,
    /// Pool services: one slot per process, each restarted when it exits.
    slots: Vec<Slot>,
    /// Set by the pool watcher when a process cannot be kept running; `poll_exits` turns it
    /// into a crash (and so a crash alert).
    pool_failed: Option<String>,
}

/// One process of a pool service.
struct Slot {
    member: PoolMember,
    /// `None` for an adopted process (watched through its port) until Pilotlight restarts it.
    child: Option<Child>,
    started: Option<Instant>,
    failures: u8,
    misses: u8,
}

impl Slot {
    fn new(member: PoolMember, child: Option<Child>) -> Self {
        let started = child.as_ref().map(|_| Instant::now());
        Slot {
            member,
            child,
            started,
            failures: 0,
            misses: 0,
        }
    }
}

/// The command for one pool process, its output appended to the service's console log.
fn member_command(m: &PoolMember, console_log: &Path) -> std::io::Result<Command> {
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(console_log)?;
    let err = log.try_clone()?;
    let mut cmd = Command::new(&m.bin);
    cmd.args(&m.args)
        .envs(&m.env)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(err));
    if m.cwd.is_dir() {
        cmd.current_dir(&m.cwd);
    }
    Ok(cmd)
}

/// Restarts the pool processes of a running entry that exited (or, adopted, stopped
/// listening). `Some(reason)` when one keeps dying young or cannot be started: the caller
/// marks the service crashed.
fn respawn_dead(e: &mut Entry, listeners: &mut Option<HashMap<u16, u32>>) -> Option<String> {
    let job = e.job.clone()?;
    let pids = job.pids();
    for slot in e.slots.iter_mut() {
        // Some(exit code) once it has gone; an adopted one (no handle) has no code to give
        let gone: Option<Option<i32>> = match slot.child.as_mut() {
            Some(c) => match c.try_wait() {
                Ok(None) => None,
                Ok(Some(st)) => Some(st.code()),
                Err(_) => Some(None),
            },
            None => {
                let l = listeners.get_or_insert_with(crate::ports::listeners);
                if l.get(&slot.member.port)
                    .is_some_and(|pid| pids.contains(pid))
                {
                    slot.misses = 0;
                    None
                } else {
                    slot.misses += 1;
                    (slot.misses >= MAX_MISSES).then_some(Some(0))
                }
            }
        };
        let Some(code) = gone else { continue };
        let exe = slot
            .member
            .bin
            .file_name()
            .map_or_else(String::new, |f| f.to_string_lossy().into_owned());
        let failed = code != Some(0) && slot.started.is_some_and(|t| t.elapsed() < YOUNG);
        slot.failures = if failed { slot.failures + 1 } else { 0 };
        if slot.failures >= MAX_FAILURES {
            let how = code.map_or_else(
                || "with no exit code".to_string(),
                |c| format!("with code {c}"),
            );
            return Some(format!(
                "{exe} on port {} keeps exiting {how} right after it starts",
                slot.member.port
            ));
        }
        if let Some(mut c) = slot.child.take() {
            let _ = c.wait();
        }
        match member_command(&slot.member, &e.console_log).and_then(|mut cmd| job.spawn(&mut cmd)) {
            Ok(c) => {
                slot.child = Some(c);
                slot.started = Some(Instant::now());
                slot.misses = 0;
            }
            Err(err) => {
                return Some(format!(
                    "cannot restart {exe} on port {}: {err}",
                    slot.member.port
                ))
            }
        }
    }
    if let Some(first) = e.slots.first().and_then(|s| s.child.as_ref()) {
        e.root_pid = Some(first.id());
    }
    None
}

/// Starts the thread that keeps a pool's processes running (see [`respawn_dead`]).
fn spawn_pool_watcher(inner: &Arc<Inner>, name: &str, generation: u64) -> CmdResult<()> {
    let (inner, name) = (inner.clone(), name.to_string());
    std::thread::Builder::new()
        .name(format!("pilotlight-pool-{name}"))
        .spawn(move || pool_loop(inner, name, generation))
        .map(|_| ())
        .map_err(|e| CmdError::Io(format!("cannot start the pool watcher: {e}")))
}

/// Restarts exited pool processes while the entry is running; ends with the entry (stopped,
/// crashed or replaced).
fn pool_loop(inner: Arc<Inner>, name: String, generation: u64) {
    let mut handles: Vec<OwnedHandle> = Vec::new();
    loop {
        // wake the moment one of them exits (or after POOL_POLL for adopted ones and changes)
        wait_any(&handles, POOL_POLL);
        handles.clear();
        let mut g = lock(&inner.entries);
        let Some(e) = g.get_mut(&name) else { return };
        if e.generation != generation
            || matches!(e.state, ServiceState::Crashed | ServiceState::Stopped)
        {
            return;
        }
        if e.state != ServiceState::Running || e.pool_failed.is_some() {
            continue;
        }
        let mut listeners = None;
        if let Some(reason) = respawn_dead(e, &mut listeners) {
            e.pool_failed = Some(reason);
            continue;
        }
        handles = e
            .slots
            .iter()
            .filter_map(|s| s.child.as_ref())
            .filter_map(dup_handle)
            .take(63)
            .collect();
    }
}

/// A copy of a child's process handle that stays valid after the `Child` is reaped.
fn dup_handle(c: &Child) -> Option<OwnedHandle> {
    let mut out: HANDLE = std::ptr::null_mut();
    // SAFETY: the source handle is valid while `c` lives (it does, under the entries lock); the
    // duplicate is owned and closed by OwnedHandle.
    let ok = unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            c.as_raw_handle() as HANDLE,
            GetCurrentProcess(),
            &mut out,
            SYNCHRONIZE,
            0,
            0,
        )
    };
    if ok == 0 {
        None
    } else {
        OwnedHandle::new(out)
    }
}

/// Waits until any of `handles` is signalled or `max` passes (just sleeps without handles).
fn wait_any(handles: &[OwnedHandle], max: Duration) {
    if handles.is_empty() {
        std::thread::sleep(max);
        return;
    }
    let raw: Vec<HANDLE> = handles.iter().map(OwnedHandle::as_raw).collect();
    // SAFETY: every handle is an open, owned duplicate; the count is at most 63.
    unsafe { WaitForMultipleObjects(raw.len() as u32, raw.as_ptr(), 0, max.as_millis() as u32) };
}

/// Waits for the processes of taken pool slots (after their job was terminated).
fn reap(slots: Vec<Slot>) {
    for mut s in slots {
        if let Some(c) = s.child.as_mut() {
            let _ = c.wait();
        }
    }
}

impl Entry {
    fn status(&self, name: &str) -> ServiceStatus {
        ServiceStatus {
            name: name.to_string(),
            state: self.state,
            pid: self.root_pid,
            started_at: self.started_at,
            last_error: self.last_error.clone(),
        }
    }

    fn job_pids(&self) -> Vec<u32> {
        self.job.as_ref().map(|j| j.pids()).unwrap_or_default()
    }

    /// `Some(reason)` once the root process has exited and nothing is left in the job.
    fn exit_reason(&mut self) -> Option<String> {
        let Some(child) = self.child.as_mut() else {
            // adopted: no process handle of our own, so an empty job is the only signal
            return (self.job.is_some() && self.job_pids().is_empty())
                .then(|| "exited".to_string());
        };
        let code = match child.try_wait() {
            Ok(Some(status)) => status.code(),
            Ok(None) => return None,
            Err(e) => return Some(format!("lost track of the process: {e}")),
        };
        if !self.job_pids().is_empty() {
            return None; // the root left but descendants still run
        }
        Some(match code {
            Some(c) => format!("exited with code {c}"),
            None => "exited".to_string(),
        })
    }
}

/// A snapshot of one managed (started by Pilotlight) service.
#[derive(Debug, Clone)]
pub struct Managed {
    pub name: String,
    pub state: ServiceState,
    pub root_pid: Option<u32>,
    pub pids: Vec<u32>,
    pub started_at: Option<u64>,
}

struct Inner {
    entries: Mutex<HashMap<String, Entry>>,
    on_change: Mutex<Option<Arc<ChangeFn>>>,
    next_generation: AtomicU64,
    /// New jobs get `KILL_ON_JOB_CLOSE` (services die with Pilotlight) unless "leave running" is on.
    kill_on_close: AtomicBool,
}

#[derive(Clone)]
pub struct Supervisor {
    inner: Arc<Inner>,
}

impl Default for Supervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl Supervisor {
    pub fn new() -> Self {
        Supervisor {
            inner: Arc::new(Inner {
                entries: Mutex::new(HashMap::new()),
                on_change: Mutex::new(None),
                next_generation: AtomicU64::new(1),
                kill_on_close: AtomicBool::new(true),
            }),
        }
    }

    /// Registers the callback invoked (outside any lock) after every state change.
    pub fn set_on_change(&self, f: impl Fn(&[ServiceStatus]) + Send + Sync + 'static) {
        *lock(&self.inner.on_change) = Some(Arc::new(f));
    }

    /// Whether services die with Pilotlight. Applies to running services' jobs straight away.
    pub fn set_kill_on_close(&self, on: bool) {
        self.inner.kill_on_close.store(on, Ordering::SeqCst);
        for e in lock(&self.inner.entries).values() {
            if let Some(j) = &e.job {
                if let Err(err) = j.set_kill_on_close(on) {
                    eprintln!("pilotlight: cannot update a service job: {err}");
                }
            }
        }
    }

    // ---- queries ------------------------------------------------------------------------

    /// Statuses of every service Pilotlight has started (running, starting, stopping or crashed).
    pub fn statuses(&self) -> Vec<ServiceStatus> {
        statuses_of(&self.inner)
    }

    /// Status of one service; `stopped` if Pilotlight is not managing it.
    pub fn status(&self, name: &str) -> ServiceStatus {
        lock(&self.inner.entries)
            .get(name)
            .map(|e| e.status(name))
            .unwrap_or_else(|| stopped_status(name))
    }

    /// PIDs currently in the service's job (empty if not managed).
    pub fn job_pids(&self, name: &str) -> Vec<u32> {
        lock(&self.inner.entries)
            .get(name)
            .map(Entry::job_pids)
            .unwrap_or_default()
    }

    /// Names in the `starting` or `running` state.
    pub fn running_names(&self) -> Vec<String> {
        let mut v: Vec<String> = lock(&self.inner.entries)
            .iter()
            .filter(|(_, e)| matches!(e.state, ServiceState::Starting | ServiceState::Running))
            .map(|(n, _)| n.clone())
            .collect();
        v.sort();
        v
    }

    /// Every entry with its root PID and job PIDs (for the monitor).
    pub fn managed(&self) -> Vec<Managed> {
        let mut v: Vec<Managed> = lock(&self.inner.entries)
            .iter()
            .map(|(n, e)| Managed {
                name: n.clone(),
                state: e.state,
                root_pid: e.root_pid,
                pids: e.job_pids(),
                started_at: e.started_at,
            })
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    // ---- start --------------------------------------------------------------------------

    pub fn start(&self, svc: &ResolvedService) -> CmdResult<ServiceStatus> {
        if let Some(e) = lock(&self.inner.entries).get(&svc.name) {
            if matches!(
                e.state,
                ServiceState::Starting | ServiceState::Running | ServiceState::Stopping
            ) {
                return Err(CmdError::Busy(
                    format!("{} is already {:?}", svc.label, e.state).to_lowercase(),
                ));
            }
        }
        let bins: Vec<&Path> = if svc.pool.is_empty() {
            vec![svc.bin.as_path()]
        } else {
            svc.pool.iter().map(|m| m.bin.as_path()).collect()
        };
        if let Some(b) = bins.iter().find(|b| !b.is_file()) {
            return Err(CmdError::not_found(format!(
                "{} not found: {}",
                svc.label,
                b.display()
            )));
        }

        if let Some(dir) = svc.console_log.parent() {
            std::fs::create_dir_all(dir)?;
        }
        rotate_if_large(&svc.console_log, MAX_CONSOLE_BYTES)?;
        let mut log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&svc.console_log)?;
        writeln!(
            log,
            "\n=== pilotlight: starting {} at {} ===",
            svc.name,
            now_ms()
        )?;
        let log_err = log.try_clone()?;

        if let Some(pid_file) = &svc.pid_file {
            let _ = std::fs::remove_file(pid_file); // stale pid files make apache/nginx refuse to start
        }

        let kill = self.inner.kill_on_close.load(Ordering::SeqCst);
        let cannot = |e: std::io::Error| CmdError::Io(format!("cannot start {}: {e}", svc.label));
        let (child, job, slots) = if svc.pool.is_empty() {
            let mut cmd = Command::new(&svc.bin);
            match &svc.raw_args {
                Some(raw) => cmd.raw_arg(raw),
                None => cmd.args(&svc.args),
            };
            cmd.envs(&svc.env)
                .stdin(Stdio::null())
                .stdout(Stdio::from(log))
                .stderr(Stdio::from(log_err));
            if svc.cwd.is_dir() {
                cmd.current_dir(&svc.cwd);
            }
            let (child, job) = spawn_in_job_with(&mut cmd, kill).map_err(cannot)?;
            (Some(child), job, Vec::new())
        } else {
            drop((log, log_err));
            let job = Job::new(kill).map_err(cannot)?;
            let mut slots = Vec::new();
            for m in &svc.pool {
                match member_command(m, &svc.console_log).and_then(|mut cmd| job.spawn(&mut cmd)) {
                    Ok(c) => slots.push(Slot::new(m.clone(), Some(c))),
                    Err(e) => {
                        job.terminate();
                        reap(slots);
                        return Err(cannot(e));
                    }
                }
            }
            (None, job, slots)
        };
        let root_pid = child
            .as_ref()
            .map(Child::id)
            .or_else(|| slots.first().and_then(|s| s.child.as_ref()).map(Child::id));

        let generation = self.inner.next_generation.fetch_add(1, Ordering::Relaxed);
        let status = {
            let mut g = lock(&self.inner.entries);
            let entry = Entry {
                state: ServiceState::Starting,
                started_at: Some(now_ms()),
                last_error: None,
                child,
                root_pid,
                job: Some(Arc::new(job)),
                generation,
                console_log: svc.console_log.clone(),
                slots,
                pool_failed: None,
            };
            let status = entry.status(&svc.name);
            g.insert(svc.name.clone(), entry);
            status
        };
        emit(&self.inner);

        let inner = self.inner.clone();
        let ports: Vec<u16> = if svc.pool.is_empty() {
            svc.port.into_iter().collect()
        } else {
            svc.pool.iter().map(|m| m.port).collect()
        };
        let (name, kind, path, timeout) = (
            svc.name.clone(),
            svc.health,
            svc.health_path.clone(),
            svc.start_timeout_ms,
        );
        std::thread::Builder::new()
            .name(format!("pilotlight-health-{name}"))
            .spawn(move || health_loop(inner, name, generation, kind, ports, path, timeout))
            .map_err(|e| CmdError::Io(format!("cannot start health thread: {e}")))?;
        if !svc.pool.is_empty() {
            spawn_pool_watcher(&self.inner, &svc.name, generation)?;
        }
        Ok(status)
    }

    /// Takes over a service that is already running outside Pilotlight (left running by an earlier
    /// Pilotlight): `pids` is its whole process tree, `root` the process at the top. It becomes
    /// `running` straight away; stop, graceful shutdown and crash detection work as usual.
    pub fn adopt(
        &self,
        svc: &ResolvedService,
        root: u32,
        pids: &[u32],
    ) -> CmdResult<ServiceStatus> {
        if let Some(e) = lock(&self.inner.entries).get(&svc.name) {
            if matches!(
                e.state,
                ServiceState::Starting | ServiceState::Running | ServiceState::Stopping
            ) {
                return Err(CmdError::Busy(
                    format!("{} is already {:?}", svc.label, e.state).to_lowercase(),
                ));
            }
        }
        let job =
            Job::adopt(pids, self.inner.kill_on_close.load(Ordering::SeqCst)).map_err(|e| {
                CmdError::Io(format!("cannot take over the running {}: {e}", svc.label))
            })?;
        let generation = self.inner.next_generation.fetch_add(1, Ordering::Relaxed);
        let status = {
            let mut g = lock(&self.inner.entries);
            let entry = Entry {
                state: ServiceState::Running,
                started_at: Some(now_ms()),
                last_error: None,
                child: None,
                root_pid: Some(root),
                job: Some(Arc::new(job)),
                generation,
                console_log: svc.console_log.clone(),
                slots: svc
                    .pool
                    .iter()
                    .map(|m| Slot::new(m.clone(), None))
                    .collect(),
                pool_failed: None,
            };
            let status = entry.status(&svc.name);
            g.insert(svc.name.clone(), entry);
            status
        };
        emit(&self.inner);
        if !svc.pool.is_empty() {
            spawn_pool_watcher(&self.inner, &svc.name, generation)?;
        }
        Ok(status)
    }

    // ---- stop ---------------------------------------------------------------------------

    /// Stops a service: the manifest's graceful `[stop]` first, then a job terminate. A stop
    /// command runs only if the process listening on the service port belongs to our job (when
    /// `require_port_owner`); a stop event needs no such check, its name carries our own PID.
    /// A crashed entry is just acknowledged (cleared).
    pub fn stop(&self, svc: &ResolvedService, port_owner: PortOwner) -> CmdResult<ServiceStatus> {
        let (job, child, root_pid, was_starting, slots) = {
            let mut g = lock(&self.inner.entries);
            let Some(e) = g.get_mut(&svc.name) else {
                return Ok(stopped_status(&svc.name));
            };
            match e.state {
                ServiceState::Stopping => {
                    return Err(CmdError::Busy(format!("{} is already stopping", svc.label)))
                }
                ServiceState::Crashed | ServiceState::Stopped | ServiceState::External => {
                    g.remove(&svc.name);
                    drop(g);
                    emit(&self.inner);
                    return Ok(stopped_status(&svc.name));
                }
                ServiceState::Starting | ServiceState::Running => {}
            }
            let was_starting = e.state == ServiceState::Starting;
            e.state = ServiceState::Stopping;
            (
                e.job.clone(),
                e.child.take(),
                e.root_pid,
                was_starting,
                std::mem::take(&mut e.slots),
            )
        };
        emit(&self.inner);

        if let (Some(job), Some(stop)) = (&job, &svc.stop) {
            let owner_ok = matches!(stop.action, StopAction::Event(_))
                || !stop.require_port_owner
                || svc
                    .port
                    .and_then(port_owner)
                    .is_some_and(|pid| job.pids().contains(&pid));
            if owner_ok {
                graceful_stop(stop, job, root_pid, was_starting);
            }
        }
        if let Some(job) = &job {
            job.terminate();
            wait_job_empty(job, TERMINATE_WAIT);
        }
        if let Some(mut child) = child {
            let _ = child.wait();
        }
        reap(slots);

        lock(&self.inner.entries).remove(&svc.name);
        emit(&self.inner);
        Ok(stopped_status(&svc.name))
    }

    /// Stops everything Pilotlight started, highest `order` first. Services without a matching
    /// manifest are terminated directly.
    pub fn stop_everything(&self, services: &[ResolvedService], port_owner: PortOwner) {
        let mut names: Vec<String> = lock(&self.inner.entries).keys().cloned().collect();
        let order_of = |n: &String| {
            services
                .iter()
                .find(|s| &s.name == n)
                .map_or(0, |s| s.order)
        };
        names.sort_by(|a, b| order_of(b).cmp(&order_of(a)).then_with(|| a.cmp(b)));
        for name in names {
            match services.iter().find(|s| s.name == name) {
                Some(svc) => {
                    let _ = self.stop(svc, port_owner);
                }
                None => self.terminate_unchecked(&name),
            }
        }
    }

    /// Terminates a managed service by name without a manifest (no graceful stop command) and
    /// forgets it. Used when its manifest no longer resolves.
    pub fn terminate_unchecked(&self, name: &str) {
        let removed = lock(&self.inner.entries).remove(name);
        if let Some(mut e) = removed {
            if let Some(j) = &e.job {
                j.terminate();
                wait_job_empty(j, TERMINATE_WAIT);
            }
            if let Some(c) = e.child.as_mut() {
                let _ = c.wait();
            }
            reap(e.slots);
        }
        emit(&self.inner);
    }

    // ---- exits --------------------------------------------------------------------------

    /// Detects `running` services whose process tree is gone and marks them `crashed`.
    /// Returns their names. Call about once a second.
    pub fn poll_exits(&self) -> Vec<String> {
        let mut pending = Vec::new();
        {
            let mut g = lock(&self.inner.entries);
            for (name, e) in g.iter_mut() {
                if e.state != ServiceState::Running {
                    continue;
                }
                if let Some(reason) = e.pool_failed.take() {
                    pending.push(begin_crash(name, e, reason));
                    continue;
                }
                if let Some(reason) = e.exit_reason() {
                    pending.push(begin_crash(name, e, format!("{reason} unexpectedly")));
                }
            }
        }
        if pending.is_empty() {
            return Vec::new();
        }
        emit(&self.inner); // crashed is visible at once; the slow cleanup runs outside the lock
        let mut crashed: Vec<String> = pending.iter().map(|c| c.name.clone()).collect();
        for c in pending {
            finish_crash(&self.inner, c);
        }
        emit(&self.inner);
        crashed.sort();
        crashed
    }
}

fn stopped_status(name: &str) -> ServiceStatus {
    ServiceStatus {
        name: name.to_string(),
        state: ServiceState::Stopped,
        pid: None,
        started_at: None,
        last_error: None,
    }
}

fn statuses_of(inner: &Inner) -> Vec<ServiceStatus> {
    let mut v: Vec<ServiceStatus> = lock(&inner.entries)
        .iter()
        .map(|(n, e)| e.status(n))
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

fn emit(inner: &Inner) {
    let cb = lock(&inner.on_change).clone();
    if let Some(cb) = cb {
        let list = statuses_of(inner);
        cb(&list);
    }
}

/// The slow half of a crash, detached from the entry so it can run without the entries lock.
struct Crash {
    name: String,
    generation: u64,
    reason: String,
    job: Option<Arc<Job>>,
    child: Option<Child>,
    slots: Vec<Slot>,
    console_log: PathBuf,
}

/// Under the lock: marks the entry crashed (reason only) and takes its job and child.
fn begin_crash(name: &str, e: &mut Entry, reason: String) -> Crash {
    e.state = ServiceState::Crashed;
    e.last_error = Some(reason.clone());
    Crash {
        name: name.to_string(),
        generation: e.generation,
        reason,
        job: e.job.take(),
        child: e.child.take(),
        slots: std::mem::take(&mut e.slots),
        console_log: e.console_log.clone(),
    }
}

/// Outside the lock: kills what is left of the job, reaps the child, then records the reason
/// plus the last console lines (unless the entry was replaced meanwhile).
fn finish_crash(inner: &Inner, c: Crash) {
    if let Some(j) = &c.job {
        j.terminate();
        wait_job_empty(j, TERMINATE_WAIT);
    }
    if let Some(mut child) = c.child {
        let _ = child.wait();
    }
    reap(c.slots);
    let tail = tail_lines(&c.console_log, 20);
    let message = if tail.is_empty() {
        c.reason
    } else {
        format!("{}\n{tail}", c.reason)
    };
    if let Some(e) = lock(&inner.entries).get_mut(&c.name) {
        if e.generation == c.generation && e.state == ServiceState::Crashed {
            e.last_error = Some(message);
        }
    }
}

/// Waits (bounded) until the job has no processes left.
fn wait_job_empty(job: &Job, max: Duration) {
    let deadline = Instant::now() + max;
    while !job.pids().is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// `ports`: every port that must answer (all of a pool's processes); none = alive is enough.
fn health_loop(
    inner: Arc<Inner>,
    name: String,
    generation: u64,
    kind: HealthKind,
    ports: Vec<u16>,
    path: String,
    timeout_ms: u64,
) {
    let started = Instant::now();
    loop {
        std::thread::sleep(POLL);

        // Is this attempt still current, and is the process alive?
        {
            let mut g = lock(&inner.entries);
            let Some(e) = g.get_mut(&name) else { return };
            if e.generation != generation || e.state != ServiceState::Starting {
                return;
            }
            if let Some(reason) = e.exit_reason() {
                let crash = begin_crash(&name, e, format!("{reason} during startup"));
                drop(g);
                emit(&inner);
                finish_crash(&inner, crash);
                emit(&inner);
                return;
            }
        }

        let answered = match kind {
            HealthKind::Tcp => ports.iter().all(|p| health::tcp(*p)),
            HealthKind::Http => ports.iter().all(|p| health::http(*p, &path)),
            _ => true, // process: alive is enough
        };
        // an answer only counts when the listener is ours (or its owner cannot be told)
        let foreign = match kind {
            HealthKind::Tcp | HealthKind::Http if answered && !ports.is_empty() => {
                let ours = lock(&inner.entries)
                    .get(&name)
                    .map(Entry::job_pids)
                    .unwrap_or_default();
                let listeners = crate::ports::listeners();
                ports.iter().find_map(|p| {
                    listeners
                        .get(p)
                        .copied()
                        .filter(|pid| !ours.contains(pid))
                        .map(|pid| (*p, pid))
                })
            }
            _ => None,
        };
        let healthy = answered && foreign.is_none();
        let timed_out = !healthy && started.elapsed() >= Duration::from_millis(timeout_ms);

        if healthy || timed_out {
            let crash = {
                let mut g = lock(&inner.entries);
                let Some(e) = g.get_mut(&name) else { return };
                if e.generation != generation || e.state != ServiceState::Starting {
                    return;
                }
                if healthy {
                    e.state = ServiceState::Running;
                    None
                } else {
                    let why = match foreign {
                        Some((p, pid)) => format!(
                            "port {p} answered, but from PID {pid}, which Pilotlight did not start"
                        ),
                        None => format!("did not become healthy within {timeout_ms} ms"),
                    };
                    Some(begin_crash(&name, e, why))
                }
            };
            emit(&inner);
            if let Some(crash) = crash {
                finish_crash(&inner, crash);
                emit(&inner);
            }
            return;
        }
    }
}

/// Asks the service to exit (stop command or named event) and waits for the job to empty
/// (or the timeout). The caller terminates whatever is left.
fn graceful_stop(stop: &ResolvedStop, job: &Job, root_pid: Option<u32>, was_starting: bool) {
    match &stop.action {
        StopAction::Command { bin, args } => {
            let needs_pid = args.iter().any(|a| a.contains("{pid}"));
            match root_pid {
                Some(pid) if needs_pid => {
                    let args: Vec<String> = args
                        .iter()
                        .map(|a| a.replace("{pid}", &pid.to_string()))
                        .collect();
                    run_stop_command(bin, &args, stop.timeout_ms, job)
                }
                // adopted: no PID of ours to name, so terminate
                None if needs_pid => {}
                _ => run_stop_command(bin, args, stop.timeout_ms, job),
            }
        }
        StopAction::Event(templates) => {
            let Some(pid) = root_pid else { return };
            let names: Vec<String> = templates
                .iter()
                .map(|t| t.replace("{pid}", &pid.to_string()))
                .collect();
            let deadline = Instant::now() + Duration::from_millis(stop.timeout_ms);
            loop {
                if names
                    .iter()
                    .any(|n| crate::util::win::signal_event(n).is_ok())
                {
                    wait_job_empty(job, deadline.saturating_duration_since(Instant::now()));
                    return;
                }
                // A running service without the event never made one: terminate straight away.
                // One still starting may not have made it yet: wait for it while the service
                // lives, so (say) mysqld is not killed in the middle of InnoDB initialisation.
                if !was_starting || job.pids().is_empty() || Instant::now() >= deadline {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

/// Runs the graceful stop command and waits for the job to empty (or the timeout).
fn run_stop_command(bin: &Path, args: &[String], timeout_ms: u64, job: &Job) {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    let Ok(mut child) = cmd.spawn() else { return };
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    while Instant::now() < deadline && !job.pids().is_empty() {
        // a stop command that failed will not make the service exit: fall through to terminate
        if matches!(child.try_wait(), Ok(Some(status)) if !status.success()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Renames `path` to `<path>.1` (replacing an older one) when it is larger than `max`.
pub fn rotate_if_large(path: &Path, max: u64) -> std::io::Result<bool> {
    match std::fs::metadata(path) {
        Ok(m) if m.len() > max => {
            let mut rotated = path.as_os_str().to_owned();
            rotated.push(".1");
            std::fs::rename(path, rotated)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// The last `n` lines of a file (reads at most the final 64 KiB), lossy UTF-8.
pub fn tail_lines(path: &Path, n: usize) -> String {
    let Ok(mut f) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(64 * 1024);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let lines: Vec<&str> = text.lines().collect();
    let skip = lines.len().saturating_sub(n);
    lines[skip..].join("\n")
}

/// A minimal resolved service for tests (also used by the lifecycle tests).
#[cfg(test)]
pub(crate) fn test_service(dir: &Path, name: &str, bin: &str, args: &[&str]) -> ResolvedService {
    ResolvedService {
        name: name.into(),
        label: name.into(),
        enabled: true,
        order: 0,
        version: None,
        versions_dir: None,
        laragon_section: name.into(),
        bin: bin.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        raw_args: None,
        cwd: dir.to_path_buf(),
        port: None,
        extra_ports: vec![],
        health: HealthKind::Process,
        health_path: "/".into(),
        start_timeout_ms: 5000,
        env: std::collections::BTreeMap::new(),
        pid_file: None,
        main_config: None,
        stop: None,
        logs: vec![],
        console_log: dir.join("logs").join(format!("{name}.console.log")),
        service_dir: None,
        php_hooks: vec![],
        pool: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    const PING: &str = "C:\\Windows\\System32\\PING.EXE";
    const CMD: &str = "C:\\Windows\\System32\\cmd.exe";

    fn svc(dir: &Path, name: &str, bin: &str, args: &[&str]) -> ResolvedService {
        test_service(dir, name, bin, args)
    }

    fn ping(dir: &Path, name: &str) -> ResolvedService {
        svc(dir, name, PING, &["-n", "30", "127.0.0.1"])
    }

    fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(10) {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("timed out waiting for {what}");
    }

    fn no_owner(_: u16) -> Option<u32> {
        None
    }

    #[test]
    fn rotation_and_tail() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.console.log");
        assert!(!rotate_if_large(&p, 10).unwrap()); // missing file
        std::fs::write(&p, "l1\nl2\nl3\nl4\n").unwrap();
        assert!(!rotate_if_large(&p, 100).unwrap());
        assert_eq!(tail_lines(&p, 2), "l3\nl4");
        assert_eq!(tail_lines(&p, 50), "l1\nl2\nl3\nl4");
        assert!(rotate_if_large(&p, 5).unwrap());
        assert!(!p.exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.console.log.1")).unwrap(),
            "l1\nl2\nl3\nl4\n"
        );
        assert_eq!(tail_lines(&p, 3), "");
    }

    #[test]
    fn start_runs_stop_cleans_and_reports_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = ping(dir.path(), "pinger");
        let pid_file = dir.path().join("stale.pid");
        std::fs::write(&pid_file, "999").unwrap();
        s.pid_file = Some(pid_file.clone());

        let sup = Supervisor::new();
        let seen = Arc::new(Mutex::new(Vec::<ServiceState>::new()));
        let seen2 = seen.clone();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls2 = calls.clone();
        sup.set_on_change(move |list| {
            calls2.fetch_add(1, Ordering::Relaxed);
            if let Some(st) = list.first() {
                seen2.lock().unwrap().push(st.state);
            }
        });

        let st = sup.start(&s).unwrap();
        assert_eq!(st.state, ServiceState::Starting);
        assert!(!pid_file.exists(), "stale pid file must be deleted");
        assert!(matches!(sup.start(&s), Err(CmdError::Busy(_))));

        wait_for("running", || {
            sup.status("pinger").state == ServiceState::Running
        });
        assert!(!sup.job_pids("pinger").is_empty());
        assert_eq!(sup.running_names(), ["pinger"]);
        let m = sup.managed();
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].root_pid, sup.status("pinger").pid);
        assert!(std::fs::read_to_string(&s.console_log)
            .unwrap()
            .contains("=== pilotlight: starting pinger"));

        let st = sup.stop(&s, &no_owner).unwrap();
        assert_eq!(st.state, ServiceState::Stopped);
        assert!(sup.job_pids("pinger").is_empty());
        assert!(sup.statuses().is_empty());
        assert!(sup.running_names().is_empty());

        let seen = seen.lock().unwrap();
        assert!(
            seen.contains(&ServiceState::Starting)
                && seen.contains(&ServiceState::Running)
                && seen.contains(&ServiceState::Stopping)
        );
        assert!(calls.load(Ordering::Relaxed) >= 4);
    }

    #[test]
    fn immediate_exit_is_crashed_with_code_and_log_tail() {
        let dir = tempfile::tempdir().unwrap();
        let s = svc(
            dir.path(),
            "boom",
            CMD,
            &["/c", "echo kaboom-line & exit 3"],
        );
        let sup = Supervisor::new();
        sup.start(&s).unwrap();
        wait_for("crashed with log tail", || {
            let st = sup.status("boom");
            st.state == ServiceState::Crashed
                && st.last_error.is_some_and(|e| e.contains("kaboom-line"))
        });
        let err = sup.status("boom").last_error.unwrap();
        assert!(err.contains("code 3"), "{err}");
        assert!(err.contains("kaboom-line"), "{err}");
        // stopping a crashed service just clears it
        assert_eq!(
            sup.stop(&s, &no_owner).unwrap().state,
            ServiceState::Stopped
        );
        assert!(sup.statuses().is_empty());
    }

    #[test]
    fn missing_binary_is_not_found() {
        let dir = tempfile::tempdir().unwrap();
        let s = svc(dir.path(), "ghost", "C:\\definitely\\not\\here.exe", &[]);
        assert!(matches!(
            Supervisor::new().start(&s),
            Err(CmdError::NotFound(_))
        ));
    }

    fn member(dir: &Path, port: u16, count: &str) -> PoolMember {
        PoolMember {
            bin: PING.into(),
            args: vec!["-n".into(), count.into(), "127.0.0.1".into()],
            env: Default::default(),
            cwd: dir.to_path_buf(),
            port,
        }
    }

    fn slot_pids(sup: &Supervisor, name: &str) -> Vec<Option<u32>> {
        lock(&sup.inner.entries)
            .get(name)
            .map(|e| {
                e.slots
                    .iter()
                    .map(|s| s.child.as_ref().map(Child::id))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn a_pool_runs_every_member_and_restarts_one_that_exits() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = ping(dir.path(), "pool");
        // the second member exits after ~4 s, old enough not to count as dying young
        s.pool = vec![
            member(dir.path(), 9001, "60"),
            member(dir.path(), 9002, "5"),
        ];
        let sup = Supervisor::new();
        sup.start(&s).unwrap();
        wait_for("running", || {
            sup.status("pool").state == ServiceState::Running
        });
        let before = slot_pids(&sup, "pool");
        assert!(before.iter().all(Option::is_some));
        assert!(
            sup.job_pids("pool").len() >= 2,
            "both members (plus their conhosts) are in the job"
        );
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(7) && slot_pids(&sup, "pool")[1] == before[1] {
            assert!(
                sup.poll_exits().is_empty(),
                "a member exiting is not a crash"
            );
            std::thread::sleep(Duration::from_millis(200));
        }
        let after = slot_pids(&sup, "pool");
        assert_eq!(after[0], before[0], "the long-lived member was left alone");
        assert_ne!(after[1], before[1], "the exited member was started again");
        assert_eq!(sup.status("pool").state, ServiceState::Running);
        sup.stop(&s, &no_owner).unwrap();
        assert!(sup.statuses().is_empty());
    }

    #[test]
    fn a_pool_member_that_keeps_failing_crashes_the_pool() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = ping(dir.path(), "badpool");
        let failing = PoolMember {
            bin: CMD.into(),
            args: vec!["/c".into(), "exit".into(), "3".into()],
            env: Default::default(),
            cwd: dir.path().to_path_buf(),
            port: 9002,
        };
        s.pool = vec![member(dir.path(), 9001, "60"), failing];
        let sup = Supervisor::new();
        sup.start(&s).unwrap();
        wait_for("running", || {
            sup.status("badpool").state == ServiceState::Running
        });
        let t = Instant::now();
        let mut crashed = Vec::new();
        while t.elapsed() < Duration::from_secs(10) && crashed.is_empty() {
            crashed = sup.poll_exits();
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(crashed, ["badpool"]);
        let st = sup.status("badpool");
        assert_eq!(st.state, ServiceState::Crashed);
        assert!(st
            .last_error
            .unwrap_or_default()
            .contains("port 9002 keeps exiting with code 3"));
        wait_for("job emptied", || sup.job_pids("badpool").is_empty());
    }

    #[test]
    fn unexpected_exit_of_a_running_service_is_detected() {
        let dir = tempfile::tempdir().unwrap();
        let s = ping(dir.path(), "victim");
        let sup = Supervisor::new();
        sup.start(&s).unwrap();
        wait_for("running", || {
            sup.status("victim").state == ServiceState::Running
        });
        assert!(sup.poll_exits().is_empty());

        // kill it behind the supervisor's back
        lock(&sup.inner.entries)
            .get("victim")
            .unwrap()
            .job
            .as_ref()
            .unwrap()
            .terminate();
        let mut crashed = Vec::new();
        wait_for("poll_exits to notice", || {
            crashed = sup.poll_exits();
            !crashed.is_empty()
        });
        assert_eq!(crashed, ["victim"]);
        assert_eq!(sup.status("victim").state, ServiceState::Crashed);
        assert!(sup
            .status("victim")
            .last_error
            .unwrap()
            .contains("unexpectedly"));
        // a crashed service can be started again
        sup.start(&s).unwrap();
        wait_for("running again", || {
            sup.status("victim").state == ServiceState::Running
        });
        sup.stop_everything(&[s], &no_owner);
        assert!(sup.statuses().is_empty());
    }

    #[test]
    fn failing_stop_command_falls_through_to_terminate_quickly() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = ping(dir.path(), "failstop");
        s.stop = Some(ResolvedStop {
            action: StopAction::Command {
                bin: CMD.into(),
                args: vec!["/c".into(), "exit".into(), "1".into()],
            },
            timeout_ms: 20_000,
            require_port_owner: false,
        });
        let sup = Supervisor::new();
        sup.start(&s).unwrap();
        wait_for("running", || {
            sup.status("failstop").state == ServiceState::Running
        });
        let t = Instant::now();
        sup.stop(&s, &no_owner).unwrap();
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "waited out the stop timeout: {:?}",
            t.elapsed()
        );
        assert!(sup.job_pids("failstop").is_empty());
        assert!(sup.statuses().is_empty());
    }

    #[test]
    fn terminate_unchecked_kills_a_service_without_a_manifest() {
        let dir = tempfile::tempdir().unwrap();
        let s = ping(dir.path(), "orphan");
        let sup = Supervisor::new();
        sup.start(&s).unwrap();
        wait_for("running", || {
            sup.status("orphan").state == ServiceState::Running
        });
        let job = lock(&sup.inner.entries)
            .get("orphan")
            .unwrap()
            .job
            .clone()
            .unwrap();
        sup.terminate_unchecked("orphan");
        assert!(job.pids().is_empty());
        assert!(sup.statuses().is_empty());
    }

    #[test]
    fn graceful_stop_runs_only_when_port_owner_is_in_the_job() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("stop-ran.txt");
        let stop = ResolvedStop {
            action: StopAction::Command {
                bin: CMD.into(),
                args: vec![
                    "/c".into(),
                    "type".into(),
                    "nul".into(),
                    ">".into(),
                    marker.to_string_lossy().into_owned(),
                ],
            },
            timeout_ms: 300,
            require_port_owner: true,
        };
        let mut s = ping(dir.path(), "guarded");
        s.port = Some(45999);
        s.stop = Some(stop);
        let sup = Supervisor::new();

        // owner is somebody else (think MySQL80): the stop command must NOT run
        sup.start(&s).unwrap();
        wait_for("running", || {
            sup.status("guarded").state == ServiceState::Running
        });
        let foreign = |_: u16| Some(4u32);
        sup.stop(&s, &foreign).unwrap();
        assert!(
            !marker.exists(),
            "graceful stop ran against a foreign port owner"
        );

        // owner is our own root process: it runs
        sup.start(&s).unwrap();
        wait_for("running", || {
            sup.status("guarded").state == ServiceState::Running
        });
        let ours = sup.status("guarded").pid.unwrap();
        sup.stop(&s, &move |_| Some(ours)).unwrap();
        assert!(
            marker.exists(),
            "graceful stop did not run for our own port owner"
        );
        assert!(sup.job_pids("guarded").is_empty());
    }

    #[test]
    fn event_stop_signals_the_pid_named_event_and_skips_missing_ones() {
        use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
        let dir = tempfile::tempdir().unwrap();
        let tag = format!("dev.pilotlight.test.stop.{}", std::process::id());
        let mut s = ping(dir.path(), "evstop");
        s.stop = Some(ResolvedStop {
            action: StopAction::Event(vec![format!("{tag}.{{pid}}")]),
            timeout_ms: 300,
            require_port_owner: false,
        });
        let sup = Supervisor::new();

        // no such event: terminate without waiting out the timeout's worth of polling for an exit
        sup.start(&s).unwrap();
        wait_for("running", || {
            sup.status("evstop").state == ServiceState::Running
        });
        sup.stop(&s, &no_owner).unwrap();
        assert!(sup.job_pids("evstop").is_empty());

        // the event exists (as mysqld would create it): it gets set
        sup.start(&s).unwrap();
        wait_for("running", || {
            sup.status("evstop").state == ServiceState::Running
        });
        let pid = sup.status("evstop").pid.unwrap();
        let w = crate::util::win::wide(&format!("{tag}.{pid}"));
        // SAFETY: manual-reset, initially unset, named event; `w` outlives the call.
        let h = crate::util::win::OwnedHandle::new(unsafe {
            CreateEventW(std::ptr::null(), 1, 0, w.as_ptr())
        })
        .unwrap();
        sup.stop(&s, &no_owner).unwrap();
        // SAFETY: `h` is a live event handle.
        assert_eq!(
            unsafe { WaitForSingleObject(h.as_raw(), 0) },
            windows_sys::Win32::Foundation::WAIT_OBJECT_0,
            "event was not set"
        );
        assert!(
            sup.job_pids("evstop").is_empty(),
            "terminate fallback did not run"
        );

        // stopped while still starting, before the event exists: wait for it, then set it
        let mut slow = s.clone();
        slow.health = HealthKind::Tcp;
        slow.port = Some(45997); // nothing listens: stays "starting"
        slow.stop = Some(ResolvedStop {
            action: StopAction::Event(vec![format!("{tag}.{{pid}}")]),
            timeout_ms: 1500,
            require_port_owner: true,
        });
        sup.start(&slow).unwrap();
        assert_eq!(sup.status("evstop").state, ServiceState::Starting);
        let pid = sup.status("evstop").pid.unwrap();
        let late_name = format!("{tag}.{pid}");
        let late = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            let w = crate::util::win::wide(&late_name);
            // SAFETY: as above.
            let h = crate::util::win::OwnedHandle::new(unsafe {
                CreateEventW(std::ptr::null(), 1, 0, w.as_ptr())
            })
            .unwrap();
            // SAFETY: `h` is a live event handle.
            (unsafe { WaitForSingleObject(h.as_raw(), 5000) }
                == windows_sys::Win32::Foundation::WAIT_OBJECT_0)
        });
        sup.stop(&slow, &no_owner).unwrap();
        assert!(
            late.join().unwrap(),
            "a late event was not waited for and set"
        );
        assert!(sup.job_pids("evstop").is_empty());
    }

    #[test]
    fn adopted_services_run_stop_and_report_exits() {
        let dir = tempfile::tempdir().unwrap();
        let s = ping(dir.path(), "adoptee");
        // an "orphan": started in a job that does not kill on close, then that job is dropped
        let mut cmd = Command::new(CMD);
        cmd.args(["/c", "ping", "-n", "60", "127.0.0.1"]);
        let (mut orphan, job) = crate::services::job::spawn_in_job_with(&mut cmd, false).unwrap();
        let pids = job.pids();
        drop(job);

        let sup = Supervisor::new();
        let st = sup.adopt(&s, orphan.id(), &pids).unwrap();
        assert_eq!(
            (st.state, st.pid),
            (ServiceState::Running, Some(orphan.id()))
        );
        assert!(
            sup.adopt(&s, orphan.id(), &pids).is_err(),
            "already running"
        );
        assert!(sup.poll_exits().is_empty());
        sup.stop(&s, &no_owner).unwrap();
        let _ = orphan.wait();
        assert_eq!(sup.status("adoptee").state, ServiceState::Stopped);

        // an adopted tree that exits on its own is reported as crashed
        let mut cmd = Command::new(CMD);
        cmd.args(["/c", "ping", "-n", "2", "127.0.0.1"]);
        let (mut short, job) = crate::services::job::spawn_in_job_with(&mut cmd, false).unwrap();
        let pids = job.pids();
        drop(job);
        sup.adopt(&s, short.id(), &pids).unwrap();
        let _ = short.wait();
        wait_for("crash detected", || sup.poll_exits() == ["adoptee"]);
    }
}
