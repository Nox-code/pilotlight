//! Process supervisor: starts services inside Job Objects, captures their console output,
//! watches health, stops them gracefully when it is safe to, and reports state changes.
//!
//! Lock discipline: the entry map is never held across IO that can block (health probes,
//! waiting for processes, the change callback).

mod pool;
mod stop;
mod watch;

use pool::*;
use stop::*;
use watch::*;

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
use windows_sys::Win32::System::Threading::{GetCurrentProcess, WaitForMultipleObjects};

use crate::util::win::{OwnedHandle, CREATE_NO_WINDOW};

use crate::error::{CmdError, CmdResult};
use crate::services::health;
use crate::services::job::{spawn_in_job_with, Job};
use crate::services::manifest::{ResolvedService, ResolvedStop, StopAction};
use crate::services::php_pool::PoolMember;
use crate::types::{HealthKind, ServiceState, ServiceStatus};
use crate::util::fs::{now_ms, rotate_if_large};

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
                    log::error!("cannot update a service job: {err}");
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
        // a locked `.1` must not stop the service starting: keep appending, try again next start
        if let Err(e) = rotate_if_large(&svc.console_log, MAX_CONSOLE_BYTES) {
            log::warn!(
                "could not roll over {} ({e}); it keeps growing until the next start",
                svc.console_log.display()
            );
        }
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
mod tests;
