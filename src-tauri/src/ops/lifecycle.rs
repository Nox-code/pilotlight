//! Start / stop / restart (single and `*_all`), the port pre-check and `stop_os_service`.

use std::collections::HashMap;
use std::time::Duration;

use crate::error::{CmdError, CmdResult};
use crate::services::guard;
use crate::services::manifest::ResolvedService;
use crate::state::AppState;
use crate::types::{ActionReport, ActionResult, ProcessRef, ServiceState, ServiceStatus};
use crate::{config, nuke, ports, winsvc};

/// Declared ports of a service (main first).
pub fn declared_ports(svc: &ResolvedService) -> Vec<u16> {
    svc.port.into_iter().chain(svc.extra_ports.iter().copied()).collect()
}

/// First declared port that something is listening on, with the owning PID (pure).
pub fn find_conflict(ports: &[u16], listeners: &HashMap<u16, u32>) -> Option<(u16, u32)> {
    ports.iter().find_map(|p| listeners.get(p).map(|pid| (*p, *pid)))
}

/// The `portInUse` message naming the owner and its Windows service (pure).
pub fn conflict_message(label: &str, port: u16, owner: &ProcessRef) -> String {
    let name = if owner.name.is_empty() { "an unknown process" } else { owner.name.as_str() };
    let svc = owner.service.as_deref().map(|s| format!(", Windows service {s}")).unwrap_or_default();
    format!("Port {port} is already in use by {name} (PID {}{svc}); {label} cannot start.", owner.pid)
}

/// Whether `name` is the Windows service hosting a process that listens on one of `ports` (pure).
pub fn owns_declared_port(name: &str, ports: &[u16], listeners: &HashMap<u16, u32>, service_pids: &HashMap<u32, String>) -> bool {
    ports.iter().filter_map(|p| listeners.get(p)).any(|pid| service_pids.get(pid).is_some_and(|s| s == name))
}

fn port_precheck(svc: &ResolvedService) -> CmdResult<()> {
    let listeners = ports::listeners();
    let Some((port, pid)) = find_conflict(&declared_ports(svc), &listeners) else { return Ok(()) };
    let sp = winsvc::service_pids();
    let owner = nuke::list_processes(&sp)
        .ok()
        .and_then(|v| v.into_iter().find(|p| p.pid == pid))
        .unwrap_or(ProcessRef { pid, name: String::new(), exe: None, service: sp.get(&pid).cloned() });
    Err(CmdError::PortInUse(conflict_message(&svc.label, port, &owner)))
}

fn check_root(state: &AppState) -> CmdResult<()> {
    if !config::validate_root(&state.root()) {
        return Err(CmdError::invalid("the root folder is not configured; choose it in Settings"));
    }
    Ok(())
}

// The functions below assume the caller holds the operation lock (`AppState::try_op`); the
// command handlers take it, and switch_php / `*_all` already hold it. None of them locks.

pub fn start(state: &AppState, name: &str) -> CmdResult<ServiceStatus> {
    let svc = state.service(name)?;
    check_root(state)?;
    guard::check(state.mode())?;
    port_precheck(&svc)?;
    state.supervisor.start(&svc)
}

pub fn stop(state: &AppState, name: &str) -> CmdResult<ServiceStatus> {
    let svc = match state.service(name) {
        Ok(svc) => svc,
        Err(e) => {
            // the manifest no longer resolves: still stop what Kiln started under that name
            if matches!(state.supervisor.status(name).state, ServiceState::Stopped) {
                return Err(e);
            }
            state.supervisor.terminate_unchecked(name);
            return Ok(state.supervisor.status(name));
        }
    };
    let listeners = ports::listeners();
    state.supervisor.stop(&svc, &|p| listeners.get(&p).copied())
}

pub fn restart(state: &AppState, name: &str) -> CmdResult<ServiceStatus> {
    stop(state, name)?;
    start(state, name)
}

fn result_of(name: &str, r: CmdResult<ServiceStatus>) -> ActionResult {
    match r {
        Ok(_) => ActionResult { name: name.to_string(), ok: true, error: None },
        Err(e) => ActionResult { name: name.to_string(), ok: false, error: Some(e) },
    }
}

/// Starts every enabled service in `order`. Already starting/running ones count as ok.
pub fn start_all(state: &AppState) -> ActionReport {
    let mut results = Vec::new();
    for e in state.entries().iter().filter(|e| e.info.enabled) {
        let name = &e.info.name;
        let running = matches!(state.supervisor.status(name).state, ServiceState::Starting | ServiceState::Running);
        results.push(if running { ActionResult { name: name.clone(), ok: true, error: None } } else { result_of(name, start(state, name)) });
    }
    ActionReport { results }
}

/// Stops enabled services (and anything else Kiln is running) in reverse `order`.
pub fn stop_all(state: &AppState) -> ActionReport {
    let mut results = Vec::new();
    let entries = state.entries();
    for e in entries.iter().rev().filter(|e| e.resolved.is_some()) {
        let name = &e.info.name;
        let active = !matches!(state.supervisor.status(name).state, ServiceState::Stopped);
        if e.info.enabled || active {
            results.push(result_of(name, stop(state, name)));
        }
    }
    // managed services without a resolvable manifest (broken, removed or renamed)
    let mut extra: Vec<String> = state.supervisor.running_names();
    extra.extend(state.supervisor.statuses().into_iter().map(|s| s.name));
    extra.sort();
    extra.dedup();
    for name in extra.into_iter().filter(|n| !entries.iter().any(|e| &e.info.name == n && e.resolved.is_some())) {
        let r = stop(state, &name);
        results.push(result_of(&name, r));
    }
    ActionReport { results }
}

pub fn restart_all(state: &AppState) -> ActionReport {
    let _ = stop_all(state);
    start_all(state)
}

/// Stops the named services, in the given order, collecting errors per name.
pub fn stop_names(state: &AppState, names: &[String]) -> Vec<(String, CmdResult<ServiceStatus>)> {
    names.iter().map(|n| (n.clone(), stop(state, n))).collect()
}

/// Stops a Windows service (UAC prompt) that holds a port declared by some manifest.
pub fn stop_os_service(state: &AppState, name: &str) -> CmdResult<()> {
    if !winsvc::is_valid_service_name(name) {
        return Err(CmdError::invalid(format!("invalid service name: {name:?}")));
    }
    let declared: Vec<u16> = state
        .entries()
        .iter()
        .flat_map(|e| e.info.port.into_iter().chain(e.info.extra_ports.iter().copied()))
        .collect();
    if !owns_declared_port(name, &declared, &ports::listeners(), &winsvc::service_pids()) {
        return Err(CmdError::invalid(format!("{name} does not currently hold a port used by a Kiln service; refusing to stop it")));
    }
    winsvc::stop_elevated(name, Duration::from_secs(15))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppPaths, KilnJson};
    use crate::services::supervisor::test_service;

    #[test]
    fn stopping_a_managed_service_whose_manifest_is_gone_terminates_it() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        crate::seed::seed_defaults(&paths).unwrap();
        let state = AppState::new(paths, KilnJson { root: root.path().to_string_lossy().into_owned(), versions: Default::default(), prefs: Default::default() });

        // not managed and unknown: still an error
        assert!(stop(&state, "ghost").is_err());

        let svc = test_service(home.path(), "ghost", "C:\\Windows\\System32\\PING.EXE", &["-n", "30", "127.0.0.1"]);
        state.supervisor.start(&svc).unwrap();
        let t = std::time::Instant::now();
        while state.supervisor.job_pids("ghost").is_empty() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(!state.supervisor.job_pids("ghost").is_empty());
        assert_eq!(stop(&state, "ghost").unwrap().state, ServiceState::Stopped);
        assert!(state.supervisor.job_pids("ghost").is_empty());
        assert!(state.supervisor.statuses().is_empty());

        // stop_all covers such leftovers too
        state.supervisor.start(&svc).unwrap();
        let report = stop_all(&state);
        assert!(report.results.iter().any(|r| r.name == "ghost" && r.ok), "{:?}", report.results);
        assert!(state.supervisor.statuses().is_empty());
    }

    #[test]
    fn conflict_names_owner_and_service() {
        let l = HashMap::from([(3306u16, 500u32)]);
        assert_eq!(find_conflict(&[80, 3306], &l), Some((3306, 500)));
        assert_eq!(find_conflict(&[80], &l), None);
        let owner = ProcessRef { pid: 500, name: "mysqld.exe".into(), exe: None, service: Some("MySQL80".into()) };
        let m = conflict_message("MySQL", 3306, &owner);
        assert!(m.contains("mysqld.exe") && m.contains("PID 500") && m.contains("MySQL80") && m.contains("3306"), "{m}");
    }

    #[test]
    fn os_service_stop_requires_a_declared_port_owner() {
        let l = HashMap::from([(3306u16, 500u32), (9999u16, 501u32)]);
        let sp = HashMap::from([(500u32, "MySQL80".to_string()), (501u32, "Other".to_string())]);
        assert!(owns_declared_port("MySQL80", &[80, 3306], &l, &sp));
        assert!(!owns_declared_port("Other", &[80, 3306], &l, &sp), "port 9999 is not declared");
        assert!(!owns_declared_port("Spooler", &[80, 3306], &l, &sp));
        assert!(!owns_declared_port("MySQL80", &[80], &l, &sp));
    }
}
