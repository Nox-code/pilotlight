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
    let mut cmd = crate::util::cmd::background(CMD);
    cmd.args(["/c", "ping", "-n", "60", "127.0.0.1"]);
    let (mut orphan, job) = crate::services::job::spawn_in_job_with(&mut cmd, false).unwrap();
    let mut pids = Vec::new();
    wait_for("cmd + ping in the job", || {
        pids = job.pids();
        pids.len() >= 2
    });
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
    let mut cmd = crate::util::cmd::background(CMD);
    cmd.args(["/c", "ping", "-n", "2", "127.0.0.1"]);
    let (mut short, job) = crate::services::job::spawn_in_job_with(&mut cmd, false).unwrap();
    let pids = job.pids();
    drop(job);
    sup.adopt(&s, short.id(), &pids).unwrap();
    let _ = short.wait();
    wait_for("crash detected", || sup.poll_exits() == ["adoptee"]);
}
