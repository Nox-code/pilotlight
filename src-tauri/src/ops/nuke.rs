//! Nuke: kill everything under the stack dirs and, only when asked, strip those dirs from the
//! user PATH.
//! Scope is `{root}\bin\php` plus the service folders ONLY (git, composer, python, `{root}\bin`
//! and friends are kept). Windows services (e.g. MySQL80) are never touched.

use std::cell::RefCell;
use std::path::PathBuf;

use crate::env::path_edit::remove_under;
use crate::error::CmdResult;
use crate::ops::PathEditFn;
use crate::state::AppState;
use crate::types::{NukePreview, NukeReport};
use crate::{env, nuke, winsvc};

fn dirs_of(state: &AppState) -> Vec<PathBuf> {
    let service_dirs: Vec<PathBuf> = state
        .resolved()
        .into_iter()
        .filter_map(|s| s.service_dir)
        .collect();
    nuke::stack_dirs(&state.root(), &service_dirs)
}

/// Read-only: what a nuke would kill, what it leaves alone, and which PATH entries it removes.
pub fn preview(state: &AppState) -> CmdResult<NukePreview> {
    let dirs = dirs_of(state);
    let (targets, skipped) = nuke::scan(&dirs, &winsvc::service_pids())?;
    let path_entries = env::read_user_path_value()
        .map(|p| remove_under(&p, &dirs).removed)
        .unwrap_or_default();
    Ok(NukePreview {
        targets,
        skipped,
        path_entries,
    })
}

pub fn run(state: &AppState, clean_path: bool) -> CmdResult<NukeReport> {
    run_with(state, clean_path, &super::real_path_edit)
}

pub fn run_with(
    state: &AppState,
    clean_path: bool,
    edit_path: PathEditFn,
) -> CmdResult<NukeReport> {
    let dirs = dirs_of(state);

    // stop what Pilotlight manages first (graceful where the manifest allows), then sweep the rest
    let listeners = crate::ports::listeners();
    let stopped = state.supervisor.running_names();
    state
        .supervisor
        .stop_everything(&state.resolved(), &|p| listeners.get(&p).copied());

    let (targets, skipped) = nuke::scan(&dirs, &winsvc::service_pids())?;
    let killed = nuke::kill(&targets)?;

    let removed = RefCell::new(Vec::new());
    let backup = if clean_path {
        let outcome = edit_path(&state.paths.backups, &|path| {
            let edit = remove_under(path, &dirs);
            *removed.borrow_mut() = edit.removed;
            edit.value
        })?;
        outcome.backup
    } else {
        None
    };

    Ok(NukeReport {
        stopped,
        killed: killed.killed,
        failed: killed.failed,
        skipped,
        path_removed: removed.into_inner(),
        path_backup: backup.map(|b| b.to_string_lossy().into_owned()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppPaths, PilotlightJson};
    use crate::env::PathEditOutcome;
    use std::path::Path;

    #[test]
    fn nuke_removes_only_stack_entries_from_a_fake_path_when_asked() {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let r = root.path().to_string_lossy().replace('/', "\\");
        std::fs::create_dir_all(root.path().join("bin/apache/httpd-2.4.0/bin")).unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        crate::seed::seed_defaults(&paths).unwrap();
        let state = AppState::new(
            paths,
            PilotlightJson {
                root: r.clone(),
                versions: Default::default(),
                prefs: Default::default(),
                sites_php: Default::default(),
                site_procs: Default::default(),
                hidden_actions: Default::default(),
                schedules: Default::default(),
                profiles: Default::default(),
            },
        );

        let before = format!("{r}\\bin\\php\\php-8.4.0;{r}\\bin\\apache\\httpd-2.4.0\\bin;{r}\\bin\\git\\cmd;C:\\Python;{r}\\bin");
        let edit = |_: &Path, f: &dyn Fn(&str) -> String| {
            let after = f(&before);
            Ok(PathEditOutcome {
                before: before.clone(),
                after,
                changed: true,
                backup: None,
            })
        };
        let report = run_with(&state, true, &edit).unwrap();
        assert_eq!(report.path_removed.len(), 2, "{:?}", report.path_removed);
        assert!(report
            .path_removed
            .iter()
            .all(|e| e.contains("bin\\php") || e.contains("bin\\apache")));
        assert!(report.killed.is_empty() && report.failed.is_empty());

        // without the opt-in, PATH is never touched
        let untouched = |_: &Path, _: &dyn Fn(&str) -> String| -> CmdResult<PathEditOutcome> {
            panic!("PATH edited without opt-in")
        };
        let report = run_with(&state, false, &untouched).unwrap();
        assert!(report.path_removed.is_empty() && report.path_backup.is_none());
    }
}
