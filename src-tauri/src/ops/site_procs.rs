//! Site processes: long-running commands that belong to a site (Vite's `npm run dev`,
//! `php artisan queue:work`, `schedule:work`, Reverb, or anything typed in). They run under the
//! same supervisor as services (Job object, console log, crash detection, stopped on quit) with
//! the supervisor key `site:<site>:<id>`, in the site folder, with the site's PHP and the stack
//! tools first on PATH.

use std::path::PathBuf;

use crate::config::SiteProcDef;
use crate::error::{CmdError, CmdResult};
use crate::services::manifest::ResolvedService;
use crate::state::AppState;
use crate::types::{HealthKind, LogSource, ServiceStatus, SiteProc};

pub const PREFIX: &str = "site:";

/// Supervisor key of a site process.
pub fn key(site: &str, id: &str) -> String {
    format!("{PREFIX}{site}:{id}")
}

/// `(site, id)` of a supervisor key, if it is a site process.
pub fn parse_key(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix(PREFIX)?.split_once(':')
}

/// A short id for a new process, unique within the site (pure).
pub fn new_id(label: &str, taken: &[SiteProcDef]) -> String {
    let base: String = label
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let base = if base.is_empty() {
        "process".to_string()
    } else {
        base.chars().take(32).collect()
    };
    let mut id = base.clone();
    let mut n = 2;
    while taken.iter().any(|d| d.id == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// Vite (Laravel's plugin) leaves `public\hot` behind when killed, and the site then keeps
/// asking a dead dev server for its assets. True for commands that run Vite.
pub fn runs_vite(command: &str) -> bool {
    let c = command.to_ascii_lowercase();
    c.contains("vite")
        || c.contains("npm run dev")
        || c.contains("yarn dev")
        || c.contains("pnpm dev")
        || c.contains("pnpm run dev")
}

fn log_path(state: &AppState, site: &str, id: &str) -> PathBuf {
    state.paths.logs.join(format!("site-{site}-{id}.log"))
}

fn log_source(state: &AppState, site: &str, def: &SiteProcDef) -> LogSource {
    LogSource {
        id: format!("proc:{site}:{}", def.id),
        label: format!("{} (output)", def.label),
        path: log_path(state, site, &def.id)
            .to_string_lossy()
            .into_owned(),
    }
}

/// Wire form of a site's processes.
pub fn list(state: &AppState, site: &str) -> Vec<SiteProc> {
    state
        .cfg()
        .site_procs
        .get(site)
        .map(|defs| {
            defs.iter()
                .map(|d| SiteProc {
                    id: d.id.clone(),
                    label: d.label.clone(),
                    command: d.command.clone(),
                    with_start_all: d.with_start_all,
                    restart_on: d.restart_on.clone(),
                    key: key(site, &d.id),
                    log: log_source(state, site, d),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Every site process log (for `read_log`).
pub fn log_sources(state: &AppState) -> Vec<LogSource> {
    state
        .cfg()
        .site_procs
        .iter()
        .flat_map(|(site, defs)| defs.iter().map(move |d| (site.clone(), d.clone())))
        .map(|(s, d)| log_source(state, &s, &d))
        .collect()
}

fn def_of(state: &AppState, site: &str, id: &str) -> CmdResult<SiteProcDef> {
    state
        .cfg()
        .site_procs
        .get(site)
        .and_then(|v| v.iter().find(|d| d.id == id).cloned())
        .ok_or_else(|| CmdError::not_found(format!("no process {id} for site {site}")))
}

/// The supervisor's view of a site process: `cmd.exe /d /s /c "<command>"` in the site folder.
pub fn resolve(state: &AppState, site: &str, id: &str) -> CmdResult<ResolvedService> {
    let def = def_of(state, site, id)?;
    let found = crate::ops::sites::found(state)
        .into_iter()
        .find(|s| s.name == site)
        .ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
    let (path, _) = crate::ops::sites::stack_path(state, &found.path);
    let mut env = std::collections::BTreeMap::new();
    env.insert("PATH".to_string(), path);
    let k = key(site, id);
    Ok(ResolvedService {
        name: k.clone(),
        label: format!("{} ({})", def.label, found.domain),
        enabled: true,
        order: 1000,
        version: None,
        versions_dir: None,
        laragon_section: k,
        bin: crate::util::win::system_dir().join("cmd.exe"),
        args: Vec::new(),
        raw_args: Some(crate::util::cmd::shell_args(&def.command)),
        cwd: found.path.clone(),
        port: None,
        extra_ports: Vec::new(),
        health: HealthKind::Process,
        health_path: "/".into(),
        start_timeout_ms: 5000,
        env,
        pid_file: None,
        main_config: None,
        stop: None,
        logs: Vec::new(),
        console_log: log_path(state, site, id),
        service_dir: None,
        php_hooks: Vec::new(),
        pool: Vec::new(),
    })
}

/// Removes the Vite hot file after a Vite process stopped (it cannot clean up when killed).
fn after_stop(state: &AppState, site: &str, id: &str) {
    let Ok(def) = def_of(state, site, id) else {
        return;
    };
    if !runs_vite(&def.command) {
        return;
    }
    if let Some(f) = crate::ops::sites::found(state)
        .into_iter()
        .find(|s| s.name == site)
    {
        let _ = std::fs::remove_file(f.path.join("public").join("hot"));
    }
}

pub fn start(state: &AppState, k: &str) -> CmdResult<ServiceStatus> {
    let (site, id) =
        parse_key(k).ok_or_else(|| CmdError::invalid(format!("not a site process: {k}")))?;
    let svc = resolve(state, site, id)?;
    state.supervisor.start(&svc)
}

pub fn stop(state: &AppState, k: &str) -> CmdResult<ServiceStatus> {
    let (site, id) =
        parse_key(k).ok_or_else(|| CmdError::invalid(format!("not a site process: {k}")))?;
    let st = match resolve(state, site, id) {
        Ok(svc) => state.supervisor.stop(&svc, &|_| None)?,
        Err(_) => {
            // its definition or site is gone: still stop what is running under that key
            state.supervisor.terminate_unchecked(k);
            state.supervisor.status(k)
        }
    };
    after_stop(state, site, id);
    Ok(st)
}

/// Label for messages about a supervisor key ("Vite (ally.test)"), if it is a site process.
pub fn label_of(state: &AppState, k: &str) -> Option<String> {
    let (site, id) = parse_key(k)?;
    let def = def_of(state, site, id).ok()?;
    Some(format!("{} ({site})", def.label))
}

/// Keys of processes flagged to start with "Start all".
pub fn with_start_all(state: &AppState) -> Vec<String> {
    state
        .cfg()
        .site_procs
        .iter()
        .flat_map(|(s, defs)| {
            defs.iter()
                .filter(|d| d.with_start_all)
                .map(move |d| key(s, &d.id))
        })
        .collect()
}

fn save(
    state: &AppState,
    change: impl FnOnce(&mut crate::config::PilotlightJson) -> CmdResult<()>,
) -> CmdResult<()> {
    let mut cfg = state.cfg_mut();
    let before = cfg.site_procs.clone();
    change(&mut cfg)?;
    if let Err(e) = crate::config::save(&state.paths, &cfg) {
        cfg.site_procs = before;
        return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
    }
    Ok(())
}

pub fn add(
    state: &AppState,
    site: &str,
    label: &str,
    command: &str,
    with_start_all: bool,
) -> CmdResult<()> {
    let (label, command) = (label.trim(), command.trim());
    if command.is_empty() || command.contains(['\r', '\n']) {
        return Err(CmdError::invalid("enter one command line"));
    }
    if !crate::ops::sites::found(state)
        .iter()
        .any(|s| s.name == site)
    {
        return Err(CmdError::not_found(format!("no site named {site}")));
    }
    let label = if label.is_empty() {
        command.to_string()
    } else {
        label.to_string()
    };
    save(state, |cfg| {
        let list = cfg.site_procs.entry(site.to_string()).or_default();
        let id = new_id(&label, list);
        list.push(SiteProcDef {
            id,
            label,
            command: command.to_string(),
            with_start_all,
            restart_on: Vec::new(),
        });
        Ok(())
    })
}

pub fn remove(state: &AppState, site: &str, id: &str) -> CmdResult<()> {
    let k = key(site, id);
    if !matches!(
        state.supervisor.status(&k).state,
        crate::types::ServiceState::Stopped
    ) {
        stop(state, &k)?;
    }
    save(state, |cfg| {
        if let Some(list) = cfg.site_procs.get_mut(site) {
            list.retain(|d| d.id != id);
            if list.is_empty() {
                cfg.site_procs.remove(site);
            }
        }
        Ok(())
    })
}

/// Stops and starts a process again (a restart after its files changed).
pub fn restart(state: &AppState, k: &str) -> CmdResult<ServiceStatus> {
    stop(state, k)?;
    start(state, k)
}

/// Saves the patterns that restart a process when their files change (checked and tidied first).
pub fn set_restart_on(
    state: &AppState,
    site: &str,
    id: &str,
    patterns: &[String],
) -> CmdResult<()> {
    let clean = crate::ops::site_watch::normalize_patterns(patterns)?;
    let folder = crate::ops::sites::found(state)
        .into_iter()
        .find(|s| s.name == site);
    if folder.is_some_and(|s| crate::ops::site_watch::scan(&s.path, &clean).is_none()) {
        return Err(CmdError::invalid(
            "these patterns cover too many files to watch; start them with a folder, such as app/**/*.php",
        ));
    }
    save(state, |cfg| {
        let d = cfg
            .site_procs
            .get_mut(site)
            .and_then(|v| v.iter_mut().find(|d| d.id == id))
            .ok_or_else(|| CmdError::not_found(format!("no process {id} for site {site}")))?;
        d.restart_on = clean;
        Ok(())
    })
}

pub fn set_with_start_all(state: &AppState, site: &str, id: &str, on: bool) -> CmdResult<()> {
    save(state, |cfg| {
        let d = cfg
            .site_procs
            .get_mut(site)
            .and_then(|v| v.iter_mut().find(|d| d.id == id))
            .ok_or_else(|| CmdError::not_found(format!("no process {id} for site {site}")))?;
        d.with_start_all = on;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(id: &str) -> SiteProcDef {
        SiteProcDef {
            id: id.into(),
            label: id.into(),
            command: "x".into(),
            with_start_all: false,
            restart_on: Vec::new(),
        }
    }

    #[test]
    fn ids_are_slugs_and_unique() {
        assert_eq!(new_id("Vite dev server", &[]), "vite-dev-server");
        assert_eq!(
            new_id("Queue: emails!", &[def("queue-emails")]),
            "queue-emails-2"
        );
        assert_eq!(
            new_id(
                "Queue: emails!",
                &[def("queue-emails"), def("queue-emails-2")]
            ),
            "queue-emails-3"
        );
        assert_eq!(new_id("!!!", &[]), "process");
    }

    #[test]
    fn keys_round_trip() {
        assert_eq!(key("ally", "vite"), "site:ally:vite");
        assert_eq!(parse_key("site:ally:vite"), Some(("ally", "vite")));
        assert_eq!(parse_key("apache"), None);
    }

    #[test]
    fn a_site_process_runs_in_the_site_folder_and_vite_cleanup_removes_the_hot_file() {
        use crate::config::{AppPaths, PilotlightJson};
        use crate::types::ServiceState;
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let site = root.path().join("www").join("demo");
        std::fs::create_dir_all(site.join("public")).unwrap();
        std::fs::create_dir_all(root.path().join("bin")).unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        let cfg = PilotlightJson {
            root: root.path().to_string_lossy().into_owned(),
            ..Default::default()
        };
        let state = AppState::new(paths, cfg);

        // "rem vite" makes it count as a Vite process without needing node
        add(
            &state,
            "demo",
            "Vite",
            "ping -n 30 127.0.0.1 & rem vite",
            false,
        )
        .unwrap();
        assert!(
            add(&state, "nope", "x", "y", false).is_err(),
            "unknown site"
        );
        assert!(
            add(&state, "demo", "x", "a\nb", false).is_err(),
            "one line only"
        );
        let procs = list(&state, "demo");
        assert_eq!(
            (procs[0].id.as_str(), procs[0].key.as_str()),
            ("vite", "site:demo:vite")
        );

        std::fs::write(site.join("public").join("hot"), "http://127.0.0.1:5173").unwrap();
        let st = crate::ops::lifecycle::start(&state, "site:demo:vite").unwrap();
        assert!(matches!(
            st.state,
            ServiceState::Starting | ServiceState::Running
        ));
        assert!(!state.supervisor.job_pids("site:demo:vite").is_empty());
        let st = crate::ops::lifecycle::stop(&state, "site:demo:vite").unwrap();
        assert_eq!(st.state, ServiceState::Stopped);
        assert!(
            !site.join("public").join("hot").exists(),
            "hot file left behind"
        );

        set_with_start_all(&state, "demo", "vite", true).unwrap();
        set_restart_on(
            &state,
            "demo",
            "vite",
            &[".env".into(), "app/**/*.php".into()],
        )
        .unwrap();
        assert_eq!(list(&state, "demo")[0].restart_on, [".env", "app/**/*.php"]);
        assert!(set_restart_on(&state, "demo", "vite", &["../up".into()]).is_err());
        assert_eq!(
            list(&state, "demo")[0].restart_on.len(),
            2,
            "a refused save changes nothing"
        );
        assert_eq!(with_start_all(&state), ["site:demo:vite"]);
        remove(&state, "demo", "vite").unwrap();
        assert!(list(&state, "demo").is_empty() && state.cfg().site_procs.is_empty());
    }

    #[test]
    fn spots_vite_commands() {
        assert!(runs_vite("npm run dev") && runs_vite("npx vite") && runs_vite("pnpm dev"));
        assert!(!runs_vite("php artisan queue:work"));
    }
}
