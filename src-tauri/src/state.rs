//! Shared application state: paths, pilotlight.json, the supervisor, the cached manifest entries and
//! the operation lock.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::config::{self, AppPaths, PilotlightJson};
use crate::error::{CmdError, CmdResult};
use crate::services::manifest::{self, ResolvedService, ServiceEntry};
use crate::services::php_pool;
use crate::services::supervisor::Supervisor;
use crate::types::Mode;

pub struct AppState {
    pub paths: AppPaths,
    pub config: RwLock<PilotlightJson>,
    pub supervisor: Supervisor,
    /// Held by switch_php, nuke, `*_all` and set_root; taken with `try_lock` (busy otherwise).
    pub op: Mutex<()>,
    /// Schedule runs: what is due, running, and each schedule's history.
    pub scheduler: crate::schedule::runner::Scheduler,
    /// Resolved manifests, reloaded on list_services / set_root / set_service_version / switch.
    entries: RwLock<Vec<ServiceEntry>>,
}

fn read<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|e| e.into_inner())
}

fn write<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(|e| e.into_inner())
}

impl AppState {
    pub fn new(paths: AppPaths, cfg: PilotlightJson) -> Self {
        let state = AppState {
            paths,
            config: RwLock::new(cfg),
            supervisor: Supervisor::new(),
            op: Mutex::new(()),
            scheduler: Default::default(),
            entries: RwLock::new(Vec::new()),
        };
        state.reload();
        state
    }

    pub fn cfg(&self) -> PilotlightJson {
        read(&self.config).clone()
    }

    /// Reads a part of the config without cloning all of it.
    pub fn with_cfg<R>(&self, f: impl FnOnce(&PilotlightJson) -> R) -> R {
        f(&read(&self.config))
    }

    pub fn cfg_mut(&self) -> RwLockWriteGuard<'_, PilotlightJson> {
        write(&self.config)
    }

    pub fn root(&self) -> PathBuf {
        read(&self.config).root_path()
    }

    pub fn mode(&self) -> Mode {
        config::detect_mode(&self.root())
    }

    /// Re-reads manifests (and laragon.ini seeding in laragon mode) and refreshes the cache.
    pub fn reload(&self) -> Vec<ServiceEntry> {
        let loaded = {
            let mut cfg = write(&self.config);
            let mut entries = manifest::load_all(&self.paths, &mut cfg).entries;
            manifest::apply_web_server(&mut entries, &cfg.prefs.web_server);
            let pinned: Vec<String> = cfg.sites_php.values().cloned().collect();
            if let Some(svc) = entries
                .iter_mut()
                .find(|e| e.info.name == php_pool::SERVICE)
                .and_then(|e| e.resolved.as_mut())
            {
                php_pool::configure(
                    svc,
                    cfg.prefs.php_processes,
                    cfg.prefs.php_max_requests,
                    &pinned,
                    &|p| p.is_file(),
                );
            }
            if let Some(e) = entries
                .iter_mut()
                .find(|e| e.info.name == php_pool::SERVICE)
            {
                if let Some(r) = &e.resolved {
                    e.info.extra_ports = r.extra_ports.clone();
                }
            }
            entries
        };
        *write(&self.entries) = loaded.clone();
        loaded
    }

    /// The cached entries (no disk access).
    pub fn entries(&self) -> Vec<ServiceEntry> {
        read(&self.entries).clone()
    }

    /// Cached entries that resolved, sorted by (order, name).
    pub fn resolved(&self) -> Vec<ResolvedService> {
        read(&self.entries)
            .iter()
            .filter_map(|e| e.resolved.clone())
            .collect()
    }

    /// One resolved service by name; a broken manifest yields its error.
    pub fn service(&self, name: &str) -> CmdResult<ResolvedService> {
        let entries = read(&self.entries);
        let e = entries
            .iter()
            .find(|e| e.info.name == name)
            .ok_or_else(|| CmdError::not_found(format!("unknown service: {name}")))?;
        e.resolved.clone().ok_or_else(|| {
            CmdError::Manifest(
                e.info
                    .error
                    .clone()
                    .unwrap_or_else(|| format!("{name} has no valid manifest")),
            )
        })
    }

    /// `try_lock` on the operation mutex; `busy` when another long operation is running.
    pub fn try_op(&self) -> CmdResult<MutexGuard<'_, ()>> {
        match self.op.try_lock() {
            Ok(g) => Ok(g),
            Err(std::sync::TryLockError::Poisoned(p)) => Ok(p.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => Err(CmdError::Busy(
                "another operation is already running".into(),
            )),
        }
    }
}
