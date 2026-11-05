//! PHP switch (plan section 0): guard -> stopping -> killing -> path -> hooks -> config ->
//! laragon.ini mirror -> restarting -> done. No automatic rollback: a failure reports the steps
//! already completed and the backups made.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use crate::env::path_edit::set_php_entry;
use crate::error::{CmdError, CmdResult};
use crate::ops::{lifecycle, win_path, PathEditFn};
use crate::services::guard;
use crate::services::manifest::HookKind;
use crate::state::AppState;
use crate::types::{Mode, PhpProgress, PhpStep, PhpSwitchReport};
use crate::{compat, config, nuke, php, winsvc};

/// Rejects anything that is not a single plain folder name (same rule the hooks apply).
pub fn check_folder_name(folder: &str) -> CmdResult<()> {
    php::hooks::check_folder(folder)
}

/// The folder must exist under `{root}\bin\php` and hold php.exe and php-cgi.exe.
pub fn validate_folder(root: &Path, folder: &str) -> CmdResult<PathBuf> {
    check_folder_name(folder)?;
    let dir = php::discover::php_root(root).join(folder);
    if !dir.is_dir() {
        return Err(CmdError::not_found(format!("PHP folder not found: {}", dir.display())));
    }
    for exe in ["php.exe", "php-cgi.exe"] {
        if !dir.join(exe).is_file() {
            return Err(CmdError::invalid(format!("{} is missing {exe}", dir.display())));
        }
    }
    Ok(dir)
}

/// Dry-runs every php hook that applies to `mode` (reads the files, rewrites / renders in
/// memory) so a missing template or a file without a PHP reference fails before anything is
/// stopped or changed.
fn preflight_hooks(state: &AppState, mode: Mode, root: &Path, folder: &str, php_dir: &Path) -> CmdResult<()> {
    let php_root_s = win_path(&php::discover::php_root(root));
    let (root_s, php_dir_s) = (win_path(root), win_path(php_dir));
    for svc in state.resolved() {
        for hook in svc.php_hooks.iter().filter(|h| h.only.applies(mode)) {
            let result = match hook.kind {
                HookKind::Rewrite => match &hook.file {
                    Some(file) => php::hooks::preflight_rewrite(file, &php_root_s, folder),
                    None => Err(CmdError::Manifest(format!("{}: rewrite hook has no file", svc.name))),
                },
                HookKind::Template => match (&hook.template, &hook.output) {
                    (Some(t), Some(_)) => php::hooks::preflight_template(t, &root_s, &php_dir_s),
                    _ => Err(CmdError::Manifest(format!("{}: template hook needs template and output", svc.name))),
                },
            };
            result.map_err(|e| e.with_suffix(&format!(" in the {} php hook (nothing was changed)", svc.name)))?;
        }
    }
    Ok(())
}

struct Progress<'a> {
    emit: &'a dyn Fn(PhpProgress),
    done: Vec<&'static str>,
    backups: Vec<String>,
}

impl Progress<'_> {
    fn begin(&self, step: PhpStep, detail: Option<String>) {
        (self.emit)(PhpProgress { step, detail });
    }

    fn finish(&mut self, step: &'static str) {
        self.done.push(step);
    }

    fn fail(&self, e: CmdError) -> CmdError {
        let done = if self.done.is_empty() { "none".to_string() } else { self.done.join(", ") };
        let backups = if self.backups.is_empty() { "none".to_string() } else { self.backups.join("; ") };
        e.with_suffix(&format!(" (steps completed: {done}; backups: {backups}; no automatic rollback)"))
    }
}

/// Production entry point: the real PATH editor.
pub fn run(state: &AppState, folder: &str, emit: &dyn Fn(PhpProgress)) -> CmdResult<PhpSwitchReport> {
    run_with(state, folder, emit, &super::real_path_edit)
}

pub fn run_with(state: &AppState, folder: &str, emit: &dyn Fn(PhpProgress), edit_path: PathEditFn) -> CmdResult<PhpSwitchReport> {
    let root = state.root();
    let mode = state.mode();
    guard::check(mode)?;
    if !config::validate_root(&root) {
        return Err(CmdError::invalid("the root folder is not configured; choose it in Settings"));
    }
    let php_dir = validate_folder(&root, folder)?;
    preflight_hooks(state, mode, &root, folder, &php_dir)?;
    let php_root = php::discover::php_root(&root);
    let backups = &state.paths.backups;

    let mut p = Progress { emit, done: Vec::new(), backups: Vec::new() };
    let mut report = PhpSwitchReport {
        from: state.cfg().versions.get("php").cloned(),
        to: folder.to_string(),
        stopped: Vec::new(),
        killed: Vec::new(),
        path_removed: Vec::new(),
        path_added: win_path(&php_dir),
        backups: Vec::new(),
        restarted: Vec::new(),
        warnings: Vec::new(),
    };

    // 2-3. remember and stop running services (reverse start order)
    let running = state.supervisor.running_names();
    let running_detail = (!running.is_empty()).then(|| running.join(", "));
    p.begin(PhpStep::Stopping, running_detail.clone());
    let order: Vec<String> = state.resolved().into_iter().map(|s| s.name).collect();
    let mut to_stop = running.clone();
    to_stop.sort_by_key(|n| std::cmp::Reverse(order.iter().position(|o| o == n)));
    for (name, r) in lifecycle::stop_names(state, &to_stop) {
        match r {
            Ok(_) => report.stopped.push(name),
            Err(e) => return Err(p.fail(e.with_suffix(&format!(" while stopping {name}")))),
        }
    }
    p.finish("stopping");

    // 4. kill leftovers under bin\php and the service dirs
    p.begin(PhpStep::Killing, None);
    let service_dirs: Vec<PathBuf> = state.resolved().into_iter().filter_map(|s| s.service_dir).collect();
    let dirs = nuke::stack_dirs(&root, &service_dirs);
    let (targets, _skipped) = nuke::scan(&dirs, &winsvc::service_pids()).map_err(|e| p.fail(e))?;
    let killed = nuke::kill(&targets).map_err(|e| p.fail(e))?;
    for f in &killed.failed {
        report.warnings.push(format!("could not kill {} (PID {}): {}", f.process.name, f.process.pid, f.error));
    }
    report.killed = killed.killed;
    p.finish("killing");

    // 5. PATH (HKCU only)
    p.begin(PhpStep::Path, Some(report.path_added.clone()));
    let removed = RefCell::new(Vec::new());
    let (php_root_s, new_dir) = (win_path(&php_root), report.path_added.clone());
    let outcome = edit_path(backups, &|path| {
        let edit = set_php_entry(path, &php_root_s, &new_dir);
        *removed.borrow_mut() = edit.removed;
        edit.value
    })
    .map_err(|e| p.fail(e))?;
    if let Some(b) = outcome.backup {
        p.backups.push(b.to_string_lossy().into_owned());
    }
    report.path_removed = removed.into_inner();
    p.finish("path");

    // 6. php_hooks of every service that applies to this mode
    p.begin(PhpStep::Hooks, None);
    let root_s = win_path(&root);
    for svc in state.resolved() {
        for hook in svc.php_hooks.iter().filter(|h| h.only.applies(mode)) {
            let result = match hook.kind {
                HookKind::Rewrite => match &hook.file {
                    Some(file) => php::hooks::apply_rewrite(file, &php_root_s, folder, backups).map(|o| o.backup),
                    None => Err(CmdError::Manifest(format!("{}: rewrite hook has no file", svc.name))),
                },
                HookKind::Template => match (&hook.template, &hook.output) {
                    (Some(t), Some(o)) => php::hooks::apply_template(t, o, &root_s, &win_path(&php_dir), backups).map(|o| o.backup),
                    _ => Err(CmdError::Manifest(format!("{}: template hook needs template and output", svc.name))),
                },
            };
            match result {
                Ok(b) => p.backups.extend(b.map(|b| b.to_string_lossy().into_owned())),
                Err(e) => return Err(p.fail(e.with_suffix(&format!(" in the {} php hook", svc.name)))),
            }
        }
    }
    p.finish("hooks");

    // 7. config, 8. laragon.ini mirror
    p.begin(PhpStep::Config, None);
    {
        let mut cfg = state.cfg_mut();
        cfg.versions.insert("php".into(), folder.to_string());
        config::save(&state.paths, &cfg).map_err(|e| p.fail(CmdError::Io(format!("cannot save kiln.json: {e}"))))?;
    }
    if mode == Mode::Laragon {
        match compat::laragon::mirror_version(&root, "php", folder, backups) {
            Ok(b) => p.backups.extend(b.map(|b| b.to_string_lossy().into_owned())),
            Err(e) => return Err(p.fail(CmdError::Io(format!("cannot update laragon.ini: {e}")))),
        }
    }
    state.reload();
    p.finish("config");

    // 9. restart what was running
    p.begin(PhpStep::Restarting, running_detail);
    for name in &running {
        match lifecycle::start(state, name) {
            Ok(_) => report.restarted.push(name.clone()),
            Err(e) => report.warnings.push(format!("{name} did not restart: {e}")),
        }
    }
    p.finish("restarting");

    p.begin(PhpStep::Done, None);
    report.backups = p.backups;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppPaths, KilnJson};
    use crate::env::PathEditOutcome;

    fn fixture() -> (tempfile::TempDir, tempfile::TempDir, AppState) {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        for v in ["php-8.4.0-nts", "php-8.3.0-nts"] {
            let d = root.path().join("bin/php").join(v);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("php.exe"), "").unwrap();
            std::fs::write(d.join("php-cgi.exe"), "").unwrap();
        }
        std::fs::create_dir_all(root.path().join("bin/apache/httpd-2.4.0/bin")).unwrap();
        std::fs::create_dir_all(root.path().join("bin/php/php-bad")).unwrap(); // no exes
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        crate::seed::seed_defaults(&paths).unwrap();
        let cfg = KilnJson { root: root.path().to_string_lossy().into_owned(), versions: Default::default(), prefs: Default::default() };
        let state = AppState::new(paths, cfg);
        (root, home, state)
    }

    #[test]
    fn rejects_bad_folder_names_and_missing_exes() {
        let (root, _h, _s) = fixture();
        for bad in ["", "..", "a\\b", "a/b", "C:x"] {
            assert!(matches!(validate_folder(root.path(), bad), Err(CmdError::Invalid(_))), "{bad}");
        }
        assert!(matches!(validate_folder(root.path(), "php-nope"), Err(CmdError::NotFound(_))));
        assert!(matches!(validate_folder(root.path(), "php-bad"), Err(CmdError::Invalid(_))));
        assert!(validate_folder(root.path(), "php-8.4.0-nts").is_ok());
    }

    #[test]
    fn standalone_switch_runs_every_step_with_a_fake_path_editor() {
        let (root, home, state) = fixture();
        let seen = RefCell::new(Vec::new());
        let progress = |p: PhpProgress| seen.borrow_mut().push(p.step);
        let fake_path = RefCell::new(String::new());
        let edit = |_: &Path, f: &dyn Fn(&str) -> String| {
            let before = "C:\\git\\cmd;C:\\x\\bin\\php\\old".to_string();
            let after = f(&before);
            *fake_path.borrow_mut() = after.clone();
            Ok(PathEditOutcome { before, after, changed: true, backup: None })
        };
        let report = run_with(&state, "php-8.4.0-nts", &progress, &edit).unwrap();
        assert_eq!(
            *seen.borrow(),
            [PhpStep::Stopping, PhpStep::Killing, PhpStep::Path, PhpStep::Hooks, PhpStep::Config, PhpStep::Restarting, PhpStep::Done]
        );
        assert_eq!(report.to, "php-8.4.0-nts");
        assert!(report.path_added.ends_with("bin\\php\\php-8.4.0-nts"));
        assert!(fake_path.borrow().starts_with(&report.path_added));
        // standalone: the template hook rendered its output, no laragon.ini was created
        let out = root.path().join("etc/kiln/apache-php.conf");
        assert!(std::fs::read_to_string(out).unwrap().contains("php-8.4.0-nts"));
        assert!(!root.path().join("usr").exists());
        assert_eq!(state.cfg().versions["php"], "php-8.4.0-nts");
        assert!(std::fs::read_to_string(home.path().join("kiln.json")).unwrap().contains("php-8.4.0-nts"));
    }

    #[test]
    fn preflight_failure_changes_nothing() {
        let (_root, home, state) = fixture();
        // the template the standalone hook renders is gone
        std::fs::remove_file(home.path().join("templates/apache-php.conf.tpl")).unwrap();
        let called = std::cell::Cell::new(false);
        let edit = |_: &Path, _: &dyn Fn(&str) -> String| {
            called.set(true);
            Err(CmdError::win32("must not be reached"))
        };
        let steps = RefCell::new(Vec::new());
        let progress = |p: PhpProgress| steps.borrow_mut().push(p.step);
        let e = run_with(&state, "php-8.4.0-nts", &progress, &edit).unwrap_err();
        assert!(e.to_string().contains("apache php hook"), "{e}");
        assert!(!called.get(), "the PATH editor was called");
        assert!(steps.borrow().is_empty(), "no step may start");
        assert!(!state.cfg().versions.contains_key("php"));
        assert!(!home.path().join("kiln.json").exists(), "kiln.json written");
    }

    #[test]
    fn failure_names_completed_steps() {
        let (_root, _home, state) = fixture();
        let edit = |_: &Path, _: &dyn Fn(&str) -> String| Err(CmdError::win32("registry exploded"));
        let e = run_with(&state, "php-8.4.0-nts", &|_| {}, &edit).unwrap_err();
        let msg = e.to_string();
        assert!(msg.contains("registry exploded") && msg.contains("stopping, killing") && msg.contains("no automatic rollback"), "{msg}");
        assert!(!state.cfg().versions.contains_key("php"), "config untouched after a failed path step");
    }
}
