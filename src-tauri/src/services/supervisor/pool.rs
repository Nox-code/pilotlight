//! Process pools (php-cgi behind Nginx): one slot per member, a watcher thread that restarts
//! members that exit, and crashing the whole pool when one keeps failing.

use super::*;

/// One process of a pool service.
pub(super) struct Slot {
    pub(super) member: PoolMember,
    /// `None` for an adopted process (watched through its port) until Pilotlight restarts it.
    pub(super) child: Option<Child>,
    pub(super) started: Option<Instant>,
    pub(super) failures: u8,
    pub(super) misses: u8,
}

impl Slot {
    pub(super) fn new(member: PoolMember, child: Option<Child>) -> Self {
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
pub(super) fn member_command(m: &PoolMember, console_log: &Path) -> std::io::Result<Command> {
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(console_log)?;
    let err = log.try_clone()?;
    let mut cmd = crate::util::cmd::background(&m.bin);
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
pub(super) fn respawn_dead(
    e: &mut Entry,
    listeners: &mut Option<HashMap<u16, u32>>,
) -> Option<String> {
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
pub(super) fn spawn_pool_watcher(inner: &Arc<Inner>, name: &str, generation: u64) -> CmdResult<()> {
    let (inner, name) = (inner.clone(), name.to_string());
    std::thread::Builder::new()
        .name(format!("pilotlight-pool-{name}"))
        .spawn(move || pool_loop(inner, name, generation))
        .map(|_| ())
        .map_err(|e| CmdError::Io(format!("cannot start the pool watcher: {e}")))
}

/// Restarts exited pool processes while the entry is running; ends with the entry (stopped,
/// crashed or replaced).
pub(super) fn pool_loop(inner: Arc<Inner>, name: String, generation: u64) {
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
pub(super) fn dup_handle(c: &Child) -> Option<OwnedHandle> {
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
pub(super) fn wait_any(handles: &[OwnedHandle], max: Duration) {
    if handles.is_empty() {
        std::thread::sleep(max);
        return;
    }
    let raw: Vec<HANDLE> = handles.iter().map(OwnedHandle::as_raw).collect();
    // SAFETY: every handle is an open, owned duplicate; the count is at most 63.
    unsafe { WaitForMultipleObjects(raw.len() as u32, raw.as_ptr(), 0, max.as_millis() as u32) };
}

/// Waits for the processes of taken pool slots (after their job was terminated).
pub(super) fn reap(slots: Vec<Slot>) {
    for mut s in slots {
        if let Some(c) = s.child.as_mut() {
            let _ = c.wait();
        }
    }
}
