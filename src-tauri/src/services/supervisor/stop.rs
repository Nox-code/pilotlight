//! Stopping a service gracefully: its stop command or event, then terminating the job.

use super::*;

/// Waits (bounded) until the job has no processes left.
pub(super) fn wait_job_empty(job: &Job, max: Duration) {
    let deadline = Instant::now() + max;
    while !job.pids().is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Asks the service to exit (stop command or named event) and waits for the job to empty
/// (or the timeout). The caller terminates whatever is left.
pub(super) fn graceful_stop(
    stop: &ResolvedStop,
    job: &Job,
    root_pid: Option<u32>,
    was_starting: bool,
) {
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
pub(super) fn run_stop_command(bin: &Path, args: &[String], timeout_ms: u64, job: &Job) {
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
