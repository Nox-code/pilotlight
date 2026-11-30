//! The PHP pool behind Nginx: its settings (process count, requests per process), what it
//! runs, and applying a change (save, restart php-fcgi, rewrite Nginx's upstreams).

use crate::config;
use crate::error::{CmdError, CmdResult};
use crate::ops::{lifecycle, sites};
use crate::services::php_pool::{self, Upstream, MAX_PROCESSES, MIN_PROCESSES, SERVICE};
use crate::state::AppState;
use crate::types::{PhpPoolGroup, PhpPoolState, ServiceState};

/// The upstreams the current settings call for (empty without a resolvable php-fcgi).
pub fn upstreams(state: &AppState) -> Vec<Upstream> {
    let Ok(svc) = state.service(SERVICE) else {
        return Vec::new();
    };
    let cfg = state.cfg();
    let pinned: Vec<String> = cfg.sites_php.values().cloned().collect();
    php_pool::plan_for(&svc, cfg.prefs.php_processes, &pinned, &|p| p.is_file())
}

/// Restarts php-fcgi when it runs, so it picks up a new pool. Assumes the operation lock.
pub fn restart_if_running(state: &AppState) -> CmdResult<bool> {
    if state.supervisor.status(SERVICE).state == ServiceState::Running {
        lifecycle::restart(state, SERVICE)?;
        return Ok(true);
    }
    Ok(false)
}

pub fn status(state: &AppState) -> PhpPoolState {
    let cfg = state.cfg();
    let pins = &cfg.sites_php;
    let groups = upstreams(state)
        .into_iter()
        .enumerate()
        .map(|(i, u)| PhpPoolGroup {
            sites: if i == 0 {
                Vec::new()
            } else {
                pins.iter()
                    .filter(|(_, f)| f.eq_ignore_ascii_case(&u.folder))
                    .map(|(s, _)| s.clone())
                    .collect()
            },
            main: i == 0,
            upstream: u.name,
            folder: u.folder,
            ports: u.ports,
            shared: u.alias,
        })
        .collect();
    PhpPoolState {
        processes: cfg.prefs.php_processes.clamp(MIN_PROCESSES, MAX_PROCESSES),
        max_requests: cfg.prefs.php_max_requests,
        min_processes: MIN_PROCESSES,
        max_processes: MAX_PROCESSES,
        xdebug_port: php_pool::XDEBUG_PORT,
        nginx: sites::web_server(state) == "nginx",
        state: state.supervisor.status(SERVICE).state,
        groups,
    }
}

/// Saves the pool settings, restarts php-fcgi if it runs and rewrites the upstreams (which
/// restarts Nginx if it runs). Assumes the operation lock.
pub fn set(state: &AppState, processes: u32, max_requests: u32) -> CmdResult<PhpPoolState> {
    if !(MIN_PROCESSES..=MAX_PROCESSES).contains(&processes) {
        return Err(CmdError::invalid(format!(
            "the process count must be between {MIN_PROCESSES} and {MAX_PROCESSES}"
        )));
    }
    {
        let mut cfg = state.cfg_mut();
        let before = cfg.prefs.clone();
        cfg.prefs.php_processes = processes;
        cfg.prefs.php_max_requests = max_requests;
        if let Err(e) = config::save(&state.paths, &cfg) {
            cfg.prefs = before;
            return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
        }
    }
    state.reload();
    restart_if_running(state)?;
    if sites::web_server(state) == "nginx" {
        sites::sync_vhosts(state)?;
    }
    Ok(status(state))
}
