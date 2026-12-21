//! The health loop each started service gets, and what happens when one crashes.

use super::*;

/// The slow half of a crash, detached from the entry so it can run without the entries lock.
pub(super) struct Crash {
    pub(super) name: String,
    pub(super) generation: u64,
    pub(super) reason: String,
    pub(super) job: Option<Arc<Job>>,
    pub(super) child: Option<Child>,
    pub(super) slots: Vec<Slot>,
    pub(super) console_log: PathBuf,
}

/// Under the lock: marks the entry crashed (reason only) and takes its job and child.
pub(super) fn begin_crash(name: &str, e: &mut Entry, reason: String) -> Crash {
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
pub(super) fn finish_crash(inner: &Inner, c: Crash) {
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

/// `ports`: every port that must answer (all of a pool's processes); none = alive is enough.
pub(super) fn health_loop(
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
