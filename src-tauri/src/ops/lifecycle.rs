//! Start / stop / restart (single and `*_all`), the port pre-check and `stop_os_service`.

use std::collections::HashMap;
use std::time::Duration;

use crate::error::{CmdError, CmdResult};
use crate::services::guard;
use crate::services::manifest::ResolvedService;
use crate::state::AppState;
use crate::types::{ActionReport, ActionResult, ProcessRef, ServiceState, ServiceStatus};
use crate::{config, nuke, ports, winsvc};

/// The tree to adopt from processes running a service's binary (pure): roots are matches whose
/// parent is not also a match (mysqld's monitor, not its server child); `all` is every root
/// plus descendants. Everything in it gets killed with the service, so parent links left over from
/// a reused PID must not count. `None` when nothing matches.
pub fn pick_tree(
    matches: &[u32],
    procs: &[crate::monitor::tree::ProcInfo],
) -> Option<(u32, Vec<u32>)> {
    let by_pid: HashMap<u32, &crate::monitor::tree::ProcInfo> =
        procs.iter().map(|p| (p.pid, p)).collect();
    let has_matching_parent = |pid: &u32| {
        by_pid.get(pid).is_some_and(|p| {
            matches.contains(&p.ppid)
                && by_pid
                    .get(&p.ppid)
                    .is_some_and(|pp| crate::monitor::tree::is_child_of(p, pp))
        })
    };
    let roots: Vec<u32> = matches
        .iter()
        .copied()
        .filter(|m| !has_matching_parent(m))
        .collect();
    let root = *roots.first()?;
    Some((root, crate::monitor::tree::descendants(&roots, procs)))
}

/// A copy of this service's binary running outside Pilotlight (left running by an earlier Pilotlight, or
/// started by hand): `(root, whole tree)`. Processes that belong to a Windows service are never
/// returned, so MySQL80 and friends are left alone.
pub fn find_unmanaged(svc: &ResolvedService) -> Option<(u32, Vec<u32>)> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let mut sys = System::new().ok()?;
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
    );
    // a pool runs php-cgi from several PHP folders: any of them counts
    let bins: Vec<String> = if svc.pool.is_empty() {
        vec![svc.bin.to_string_lossy().into_owned()]
    } else {
        svc.pool
            .iter()
            .map(|m| m.bin.to_string_lossy().into_owned())
            .collect()
    };
    let services = winsvc::service_pids();
    let me = std::process::id();
    let procs: Vec<crate::monitor::tree::ProcInfo> = sys
        .processes()
        .iter()
        .map(|(pid, p)| crate::monitor::tree::ProcInfo {
            pid: pid.as_u32(),
            ppid: p.parent().map_or(0, |x| x.as_u32()),
            cpu: 0.0,
            mem: 0,
            start_secs: p.start_time(),
        })
        .collect();
    let matches: Vec<u32> = sys
        .processes()
        .iter()
        .filter(|(pid, p)| {
            let pid = pid.as_u32();
            pid != me
                && !services.contains_key(&pid)
                && p.exe().is_some_and(|e| {
                    bins.iter()
                        .any(|b| crate::util::paths::same_path(&e.to_string_lossy(), b))
                })
        })
        .map(|(pid, _)| pid.as_u32())
        .collect();
    pick_tree(&matches, &procs)
}

/// Adopts every enabled service whose binary is already running outside Pilotlight (startup, after
/// an earlier Pilotlight left them running). Returns the names adopted.
pub fn adopt_running(state: &AppState) -> Vec<String> {
    if !config::validate_root(&state.root()) || guard::check(state.mode()).is_err() {
        return Vec::new();
    }
    let mut adopted = Vec::new();
    for svc in state.resolved().into_iter().filter(|s| s.enabled) {
        if state.supervisor.status(&svc.name).state != ServiceState::Stopped {
            continue;
        }
        if let Some((root, pids)) = find_unmanaged(&svc) {
            match state.supervisor.adopt(&svc, root, &pids) {
                Ok(_) => adopted.push(svc.name.clone()),
                Err(e) => log::warn!("cannot adopt {}: {e}", svc.name),
            }
        }
    }
    adopted
}

/// Declared ports of a service (main first).
pub fn declared_ports(svc: &ResolvedService) -> Vec<u16> {
    svc.port
        .into_iter()
        .chain(svc.extra_ports.iter().copied())
        .collect()
}

/// First declared port that something is listening on, with the owning PID (pure).
pub fn find_conflict(ports: &[u16], listeners: &HashMap<u16, u32>) -> Option<(u16, u32)> {
    ports
        .iter()
        .find_map(|p| listeners.get(p).map(|pid| (*p, *pid)))
}

/// The `portInUse` message naming the owner and its Windows service (pure).
pub fn conflict_message(label: &str, port: u16, owner: &ProcessRef) -> String {
    let name = if owner.name.is_empty() {
        "an unknown process"
    } else {
        owner.name.as_str()
    };
    let svc = owner
        .service
        .as_deref()
        .map(|s| format!(", Windows service {s}"))
        .unwrap_or_default();
    format!(
        "Port {port} is already in use by {name} (PID {}{svc}); {label} cannot start.",
        owner.pid
    )
}

/// Whether `name` is the Windows service hosting a process that listens on one of `ports` (pure).
pub fn owns_declared_port(
    name: &str,
    ports: &[u16],
    listeners: &HashMap<u16, u32>,
    service_pids: &HashMap<u32, String>,
) -> bool {
    ports
        .iter()
        .filter_map(|p| listeners.get(p))
        .any(|pid| service_pids.get(pid).is_some_and(|s| s == name))
}

fn port_precheck(svc: &ResolvedService) -> CmdResult<()> {
    let listeners = ports::listeners();
    let Some((port, pid)) = find_conflict(&declared_ports(svc), &listeners) else {
        return Ok(());
    };
    let sp = winsvc::service_pids();
    let owner = nuke::list_processes(&sp)
        .ok()
        .and_then(|v| v.into_iter().find(|p| p.pid == pid))
        .unwrap_or(ProcessRef {
            pid,
            name: String::new(),
            exe: None,
            service: sp.get(&pid).cloned(),
        });
    Err(CmdError::PortInUse(conflict_message(
        &svc.label, port, &owner,
    )))
}

fn check_root(state: &AppState) -> CmdResult<()> {
    if !config::validate_root(&state.root()) {
        return Err(CmdError::invalid(
            "the root folder is not configured; choose it in Settings",
        ));
    }
    Ok(())
}

// The functions below assume the caller holds the operation lock (`AppState::try_op`); the
// command handlers take it, and switch_php / `*_all` already hold it. None of them locks.

pub fn start(state: &AppState, name: &str) -> CmdResult<ServiceStatus> {
    if name.starts_with(crate::ops::site_procs::PREFIX) {
        return crate::ops::site_procs::start(state, name);
    }
    let svc = state.service(name)?;
    check_root(state)?;
    guard::check(state.mode())?;
    // already running outside Pilotlight (left running by an earlier Pilotlight): take it over, don't fail on its port
    if !matches!(
        state.supervisor.status(name).state,
        ServiceState::Starting | ServiceState::Running | ServiceState::Stopping
    ) {
        if let Some((root, pids)) = find_unmanaged(&svc) {
            return state.supervisor.adopt(&svc, root, &pids);
        }
    }
    port_precheck(&svc)?;
    state.supervisor.start(&svc)
}

/// Starts a stopped service once with `extra` appended to its manifest args (MySQL's
/// `--init-file` for a password reset). Never adopts: stop any running copy first.
pub fn start_with_args(state: &AppState, name: &str, extra: &[String]) -> CmdResult<ServiceStatus> {
    let mut svc = state.service(name)?;
    check_root(state)?;
    guard::check(state.mode())?;
    if !matches!(
        state.supervisor.status(name).state,
        ServiceState::Stopped | ServiceState::Crashed
    ) {
        return Err(CmdError::Busy(format!("{} is still running", svc.label)));
    }
    port_precheck(&svc)?;
    if svc.raw_args.is_some() {
        return Err(CmdError::invalid(format!(
            "{} does not take extra arguments",
            svc.label
        )));
    }
    svc.args.extend(extra.iter().cloned());
    state.supervisor.start(&svc)
}

pub fn stop(state: &AppState, name: &str) -> CmdResult<ServiceStatus> {
    if name.starts_with(crate::ops::site_procs::PREFIX) {
        return crate::ops::site_procs::stop(state, name);
    }
    let svc = match state.service(name) {
        Ok(svc) => svc,
        Err(e) => {
            // the manifest no longer resolves: still stop what Pilotlight started under that name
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
        Ok(_) => ActionResult {
            name: name.to_string(),
            ok: true,
            error: None,
        },
        Err(e) => ActionResult {
            name: name.to_string(),
            ok: false,
            error: Some(e),
        },
    }
}

/// Starts every enabled service in `order`. Already starting/running ones count as ok.
pub fn start_all(state: &AppState) -> ActionReport {
    let mut results = Vec::new();
    for e in state.entries().iter().filter(|e| e.info.enabled) {
        let name = &e.info.name;
        let running = matches!(
            state.supervisor.status(name).state,
            ServiceState::Starting | ServiceState::Running
        );
        results.push(if running {
            ActionResult {
                name: name.clone(),
                ok: true,
                error: None,
            }
        } else {
            result_of(name, start(state, name))
        });
    }
    // site processes flagged "with Start all" (Vite, queue workers...) after the services
    for k in crate::ops::site_procs::with_start_all(state) {
        let running = matches!(
            state.supervisor.status(&k).state,
            ServiceState::Starting | ServiceState::Running
        );
        if !running {
            results.push(result_of(&k, start(state, &k)));
        }
    }
    ActionReport { results }
}

/// Stops enabled services (and anything else Pilotlight is running) in reverse `order`.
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
    for name in extra.into_iter().filter(|n| {
        !entries
            .iter()
            .any(|e| &e.info.name == n && e.resolved.is_some())
    }) {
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
    crate::util::sandbox::guard("stopping a Windows service")?;
    if !winsvc::is_valid_service_name(name) {
        return Err(CmdError::invalid(format!("invalid service name: {name:?}")));
    }
    let declared: Vec<u16> = state
        .entries()
        .iter()
        .flat_map(|e| {
            e.info
                .port
                .into_iter()
                .chain(e.info.extra_ports.iter().copied())
        })
        .collect();
    if !owns_declared_port(
        name,
        &declared,
        &ports::listeners(),
        &winsvc::service_pids(),
    ) {
        return Err(CmdError::invalid(format!("{name} does not currently hold a port used by a Pilotlight service; refusing to stop it")));
    }
    winsvc::stop_elevated(name, Duration::from_secs(15))
}

/// Selects an installed version folder of a stopped service (pilotlight.json, and laragon.ini in
/// Laragon mode), reloads the manifests, and re-points the user PATH when the user put that
/// service's tools on it (MySQL). Returns a note when PATH changed.
pub fn set_service_version(
    state: &AppState,
    name: &str,
    folder: &str,
    edit_path: crate::ops::PathEditFn,
) -> CmdResult<crate::types::ServiceVersionReport> {
    let entry = state
        .entries()
        .into_iter()
        .find(|e| e.info.name == name)
        .ok_or_else(|| CmdError::not_found(format!("unknown service: {name}")))?;
    if !entry.info.versions.iter().any(|v| v == folder) {
        return Err(CmdError::invalid(format!(
            "{folder} is not an installed version of {name}"
        )));
    }
    if !matches!(state.supervisor.status(name).state, ServiceState::Stopped) {
        return Err(CmdError::invalid(format!(
            "stop {name} before changing its version"
        )));
    }
    let root = state.root();
    {
        let mut cfg = state.cfg_mut();
        let previous = cfg.versions.insert(name.to_string(), folder.to_string());
        if let Err(e) = config::save(&state.paths, &cfg) {
            match previous {
                Some(p) => cfg.versions.insert(name.to_string(), p),
                None => cfg.versions.remove(name),
            };
            return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
        }
    }
    if config::detect_mode(&root) == crate::types::Mode::Laragon {
        let section = entry
            .resolved
            .as_ref()
            .map_or(name, |r| r.laragon_section.as_str());
        crate::compat::laragon::mirror_version(&root, section, folder, &state.paths.backups)
            .map_err(|e| CmdError::Io(format!("saved, but could not update laragon.ini: {e}")))?;
    }
    let service = state
        .reload()
        .into_iter()
        .find(|e| e.info.name == name)
        .map(|e| e.info)
        .ok_or_else(|| CmdError::not_found(format!("unknown service: {name}")))?;
    let path = match name {
        "mysql" => crate::install::follow_path(state, crate::types::Tool::Mysql, edit_path),
        "postgresql" => {
            crate::install::follow_path(state, crate::types::Tool::Postgresql, edit_path)
        }
        _ => None,
    };
    Ok(crate::types::ServiceVersionReport { service, path })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppPaths, PilotlightJson};
    use crate::services::supervisor::test_service;

    #[test]
    fn stopping_a_managed_service_whose_manifest_is_gone_terminates_it() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        crate::seed::seed_defaults(&paths).unwrap();
        let state = AppState::new(
            paths,
            PilotlightJson {
                root: root.path().to_string_lossy().into_owned(),
                versions: Default::default(),
                prefs: Default::default(),
                sites_php: Default::default(),
                site_procs: Default::default(),
                hidden_actions: Default::default(),
                schedules: Default::default(),
                profiles: Default::default(),
            },
        );

        // not managed and unknown: still an error
        assert!(stop(&state, "ghost").is_err());

        let svc = test_service(
            home.path(),
            "ghost",
            "C:\\Windows\\System32\\PING.EXE",
            &["-n", "30", "127.0.0.1"],
        );
        state.supervisor.start(&svc).unwrap();
        let t = std::time::Instant::now();
        while state.supervisor.job_pids("ghost").is_empty() && t.elapsed() < Duration::from_secs(5)
        {
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(!state.supervisor.job_pids("ghost").is_empty());
        assert_eq!(stop(&state, "ghost").unwrap().state, ServiceState::Stopped);
        assert!(state.supervisor.job_pids("ghost").is_empty());
        assert!(state.supervisor.statuses().is_empty());

        // stop_all covers such leftovers too
        state.supervisor.start(&svc).unwrap();
        let report = stop_all(&state);
        assert!(
            report.results.iter().any(|r| r.name == "ghost" && r.ok),
            "{:?}",
            report.results
        );
        assert!(state.supervisor.statuses().is_empty());
    }

    #[test]
    fn a_mysql_switch_moves_its_path_entry_only_when_there_is_one() {
        use std::cell::RefCell;
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        for v in ["mysql-8.4.0-winx64", "mariadb-12.3.3-winx64"] {
            let bin = root.path().join("bin").join("mysql").join(v).join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join("mysqld.exe"), "").unwrap();
        }
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        crate::seed::seed_defaults(&paths).unwrap();
        let state = AppState::new(
            paths,
            PilotlightJson {
                root: root.path().to_string_lossy().into_owned(),
                ..Default::default()
            },
        );
        let mysql_bin = |v: &str| {
            crate::ops::win_path(&root.path().join("bin").join("mysql").join(v).join("bin"))
        };

        let path = RefCell::new(format!(r"C:\a;{};C:\b", mysql_bin("mysql-8.4.0-winx64")));
        let edit = |_: &std::path::Path, f: &dyn Fn(&str) -> String| {
            let before = path.borrow().clone();
            let after = f(&before);
            *path.borrow_mut() = after.clone();
            Ok(crate::env::PathEditOutcome {
                changed: before != after,
                before,
                after,
                backup: None,
            })
        };
        let r = set_service_version(&state, "mysql", "mariadb-12.3.3-winx64", &edit).unwrap();
        assert_eq!(r.service.version.as_deref(), Some("mariadb-12.3.3-winx64"));
        let want = mysql_bin("mariadb-12.3.3-winx64");
        assert_eq!(*path.borrow(), format!(r"C:\a;{want};C:\b"));
        assert_eq!(r.path, Some(format!("PATH now has {want}")));
        // switching to the version PATH already has: nothing to say
        assert_eq!(
            set_service_version(&state, "mysql", "mariadb-12.3.3-winx64", &edit)
                .unwrap()
                .path,
            None
        );

        // MySQL never added to PATH: PATH is left alone
        *path.borrow_mut() = r"C:\a;C:\b".to_string();
        assert_eq!(
            set_service_version(&state, "mysql", "mysql-8.4.0-winx64", &edit)
                .unwrap()
                .path,
            None
        );
        assert_eq!(*path.borrow(), r"C:\a;C:\b");
    }

    #[test]
    fn conflict_names_owner_and_service() {
        let l = HashMap::from([(3306u16, 500u32)]);
        assert_eq!(find_conflict(&[80, 3306], &l), Some((3306, 500)));
        assert_eq!(find_conflict(&[80], &l), None);
        let owner = ProcessRef {
            pid: 500,
            name: "mysqld.exe".into(),
            exe: None,
            service: Some("MySQL80".into()),
        };
        let m = conflict_message("MySQL", 3306, &owner);
        assert!(
            m.contains("mysqld.exe")
                && m.contains("PID 500")
                && m.contains("MySQL80")
                && m.contains("3306"),
            "{m}"
        );
    }

    #[test]
    fn os_service_stop_requires_a_declared_port_owner() {
        let l = HashMap::from([(3306u16, 500u32), (9999u16, 501u32)]);
        let sp = HashMap::from([
            (500u32, "MySQL80".to_string()),
            (501u32, "Other".to_string()),
        ]);
        assert!(owns_declared_port("MySQL80", &[80, 3306], &l, &sp));
        assert!(
            !owns_declared_port("Other", &[80, 3306], &l, &sp),
            "port 9999 is not declared"
        );
        assert!(!owns_declared_port("Spooler", &[80, 3306], &l, &sp));
        assert!(!owns_declared_port("MySQL80", &[80], &l, &sp));
    }

    #[test]
    fn pick_tree_roots_at_the_topmost_match() {
        use crate::monitor::tree::ProcInfo;
        let p = |pid, ppid| ProcInfo {
            pid,
            ppid,
            cpu: 0.0,
            mem: 0,
            start_secs: 1_000,
        };
        // explorer(1) -> mysqld monitor(10) -> mysqld server(11) -> helper(12)
        let procs = [p(1, 0), p(10, 1), p(11, 10), p(12, 11), p(20, 1)];
        let (root, all) = pick_tree(&[11, 10], &procs).unwrap();
        assert_eq!(root, 10);
        assert_eq!(all, [10, 11, 12]);
        assert!(pick_tree(&[], &procs).is_none());
    }

    #[test]
    fn pick_tree_leaves_out_programs_that_only_share_a_reused_parent_pid() {
        use crate::monitor::tree::ProcInfo;
        let p = |pid, ppid, start_secs| ProcInfo {
            pid,
            ppid,
            cpu: 0.0,
            mem: 0,
            start_secs,
        };
        // mysqld got PID 10, once the parent of a browser (20) and of an older mysqld (30)
        let procs = [
            p(10, 1, 500),
            p(11, 10, 501),
            p(20, 10, 100),
            p(21, 20, 600),
            p(30, 10, 200),
        ];
        let (root, all) = pick_tree(&[10, 11, 30], &procs).unwrap();
        assert_eq!(root, 10);
        assert_eq!(
            all,
            [10, 30, 11],
            "the browser stays out, both mysqlds are in"
        );
    }
}
