//! PHP switch (plan section 0): guard -> stopping -> killing -> path -> hooks -> config ->
//! laragon.ini mirror -> restarting -> done. A failure after stopping puts back every change
//! already made (PATH, hook files, pilotlight.json, laragon.ini, from the backups taken on the way)
//! and restarts what was running.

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
        return Err(CmdError::not_found(format!(
            "PHP folder not found: {}",
            dir.display()
        )));
    }
    for exe in ["php.exe", "php-cgi.exe"] {
        if !dir.join(exe).is_file() {
            return Err(CmdError::invalid(format!(
                "{} is missing {exe}",
                dir.display()
            )));
        }
    }
    Ok(dir)
}

/// Dry-runs every php hook that applies to `mode` (reads the files, rewrites / renders in
/// memory) so a missing template or a file without a PHP reference fails before anything is
/// stopped or changed.
fn preflight_hooks(
    state: &AppState,
    mode: Mode,
    root: &Path,
    folder: &str,
    php_dir: &Path,
) -> CmdResult<()> {
    let php_root_s = win_path(&php::discover::php_root(root));
    let (root_s, php_dir_s) = (win_path(root), win_path(php_dir));
    for svc in state.resolved() {
        for hook in svc.php_hooks.iter().filter(|h| h.only.applies(mode)) {
            let result = match hook.kind {
                HookKind::Rewrite => match &hook.file {
                    Some(file) => php::hooks::preflight_rewrite(file, &php_root_s, folder),
                    None => Err(CmdError::Manifest(format!(
                        "{}: rewrite hook has no file",
                        svc.name
                    ))),
                },
                HookKind::Template => match (&hook.template, &hook.output) {
                    (Some(t), Some(_)) => php::hooks::preflight_template(t, &root_s, &php_dir_s),
                    _ => Err(CmdError::Manifest(format!(
                        "{}: template hook needs template and output",
                        svc.name
                    ))),
                },
            };
            result.map_err(|e| {
                e.with_suffix(&format!(
                    " in the {} php hook (nothing was changed)",
                    svc.name
                ))
            })?;
        }
    }
    Ok(())
}

/// One change the switch made, recorded so a later failure can put it back.
#[derive(Debug)]
enum Undo {
    /// The user PATH value before the switch.
    Path(String),
    /// A file Pilotlight wrote: restore `backup`, or delete `target` when it did not exist before.
    File {
        target: PathBuf,
        backup: Option<PathBuf>,
    },
    /// `versions.php` before the switch.
    Config(Option<String>),
}

struct Progress<'a> {
    emit: &'a dyn Fn(PhpProgress),
    done: Vec<&'static str>,
    backups: Vec<String>,
    undo: Vec<Undo>,
}

impl Progress<'_> {
    fn begin(&self, step: PhpStep, detail: Option<String>) {
        (self.emit)(PhpProgress { step, detail });
    }

    fn finish(&mut self, step: &'static str) {
        self.done.push(step);
    }

    fn file(&mut self, target: &Path, backup: Option<PathBuf>) {
        self.backups
            .extend(backup.as_ref().map(|b| b.to_string_lossy().into_owned()));
        self.undo.push(Undo::File {
            target: target.to_path_buf(),
            backup,
        });
    }
}

/// Puts back every recorded change, newest first. Returns what could not be restored.
fn roll_back(state: &AppState, undo: Vec<Undo>, edit_path: PathEditFn) -> Vec<String> {
    let mut problems = Vec::new();
    for u in undo.into_iter().rev() {
        let r: Result<(), String> = match &u {
            Undo::Path(before) => edit_path(&state.paths.backups, &|_| before.clone())
                .map(|_| ())
                .map_err(|e| format!("PATH: {e}")),
            Undo::File {
                target,
                backup: Some(b),
            } => std::fs::read(b)
                .and_then(|bytes| crate::util::fs::write_atomic(target, &bytes))
                .map_err(|e| format!("{}: {e}", target.display())),
            Undo::File {
                target,
                backup: None,
            } => match std::fs::remove_file(target) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("{}: {e}", target.display()))
                }
                _ => Ok(()),
            },
            Undo::Config(prev) => {
                let mut cfg = state.cfg_mut();
                match prev {
                    Some(v) => cfg.versions.insert("php".into(), v.clone()),
                    None => cfg.versions.remove("php"),
                };
                config::save(&state.paths, &cfg).map_err(|e| format!("pilotlight.json: {e}"))
            }
        };
        if let Err(e) = r {
            problems.push(e);
        }
    }
    state.reload();
    problems
}

/// Production entry point: the real PATH editor.
pub fn run(
    state: &AppState,
    folder: &str,
    emit: &dyn Fn(PhpProgress),
) -> CmdResult<PhpSwitchReport> {
    run_with(state, folder, emit, &super::real_path_edit)
}

pub fn run_with(
    state: &AppState,
    folder: &str,
    emit: &dyn Fn(PhpProgress),
    edit_path: PathEditFn,
) -> CmdResult<PhpSwitchReport> {
    let root = state.root();
    let mode = state.mode();
    guard::check(mode)?;
    if !config::validate_root(&root) {
        return Err(CmdError::invalid(
            "the root folder is not configured; choose it in Settings",
        ));
    }
    let php_dir = validate_folder(&root, folder)?;
    preflight_hooks(state, mode, &root, folder, &php_dir)?;

    let mut p = Progress {
        emit,
        done: Vec::new(),
        backups: Vec::new(),
        undo: Vec::new(),
    };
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
    let running = state.supervisor.running_names();
    let running_detail = (!running.is_empty()).then(|| running.join(", "));

    if let Err(e) = steps(
        state,
        folder,
        mode,
        &root,
        edit_path,
        &mut p,
        &mut report,
        &running,
    ) {
        // put everything back, then bring the old stack up again
        let done = if p.done.is_empty() {
            "none".to_string()
        } else {
            p.done.join(", ")
        };
        let changed = !p.undo.is_empty();
        let problems = roll_back(state, std::mem::take(&mut p.undo), edit_path);
        sync_nginx_upstreams(state);
        let restart_failed: Vec<String> = running
            .iter()
            .filter(|n| lifecycle::start(state, n).is_err())
            .cloned()
            .collect();
        let mut tail = format!(" (steps completed: {done}; ");
        tail += &match (changed, problems.is_empty()) {
            (false, _) => "nothing had been changed".to_string(),
            (true, true) => "every change was rolled back".to_string(),
            (true, false) => format!(
                "rollback incomplete, check: {}; backups: {}",
                problems.join("; "),
                p.backups.join("; ")
            ),
        };
        if !restart_failed.is_empty() {
            tail += &format!("; did not restart: {}", restart_failed.join(", "));
        }
        tail.push(')');
        return Err(e.with_suffix(&tail));
    }

    // Nginx's PHP upstreams follow the stack's PHP (pinned versions get the next ports)
    if let Some(w) = sync_nginx_upstreams(state) {
        report.warnings.push(w);
    }
    if let Some(w) = mod_php_warning(state, mode, &root, folder) {
        report.warnings.push(w);
    }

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

/// A warning when Laragon's Apache loads PHP through mod_php.conf, which the switch does not
/// change: Apache keeps serving the PHP that file names.
fn mod_php_warning(state: &AppState, mode: Mode, root: &Path, folder: &str) -> Option<String> {
    if mode != Mode::Laragon {
        return None;
    }
    let main = state
        .resolved()
        .into_iter()
        .find(|s| s.name == "apache")?
        .main_config?;
    let m = php::apache_mode::detect(root, &main)?;
    let serves = m.folder.as_deref().unwrap_or("the PHP mod_php.conf names");
    if m.folder.as_deref() == Some(folder) {
        return None;
    }
    Some(format!(
        "Apache loads PHP through mod_php.conf, so it still serves {serves}, not {folder}. Use mod_fcgid on the PHP page to have Apache follow the switch."
    ))
}

/// Rewrites Pilotlight's Nginx files when Nginx serves the sites; a warning when that failed.
fn sync_nginx_upstreams(state: &AppState) -> Option<String> {
    if crate::ops::sites::web_server(state) != "nginx" {
        return None;
    }
    crate::ops::sites::sync_vhosts(state)
        .err()
        .map(|e| format!("Nginx's PHP upstreams were not rewritten: {e}"))
}

/// Steps 2-8. Every change is recorded in `p.undo` before the next step can fail.
#[allow(clippy::too_many_arguments)]
fn steps(
    state: &AppState,
    folder: &str,
    mode: Mode,
    root: &Path,
    edit_path: PathEditFn,
    p: &mut Progress,
    report: &mut PhpSwitchReport,
    running: &[String],
) -> CmdResult<()> {
    let php_root = php::discover::php_root(root);
    let php_dir = php_root.join(folder);
    let backups = &state.paths.backups;

    // 2-3. stop running services (reverse start order)
    p.begin(
        PhpStep::Stopping,
        (!running.is_empty()).then(|| running.join(", ")),
    );
    let order: Vec<String> = state.resolved().into_iter().map(|s| s.name).collect();
    let mut to_stop = running.to_vec();
    to_stop.sort_by_key(|n| std::cmp::Reverse(order.iter().position(|o| o == n)));
    for (name, r) in lifecycle::stop_names(state, &to_stop) {
        match r {
            Ok(_) => report.stopped.push(name),
            Err(e) => return Err(e.with_suffix(&format!(" while stopping {name}"))),
        }
    }
    p.finish("stopping");

    // 4. kill leftovers under bin\php and the service dirs
    p.begin(PhpStep::Killing, None);
    let service_dirs: Vec<PathBuf> = state
        .resolved()
        .into_iter()
        .filter_map(|s| s.service_dir)
        .collect();
    let dirs = nuke::stack_dirs(root, &service_dirs);
    let (targets, _skipped) = nuke::scan(&dirs, &winsvc::service_pids())?;
    let killed = nuke::kill(&targets)?;
    for f in &killed.failed {
        report.warnings.push(format!(
            "could not kill {} (PID {}): {}",
            f.process.name, f.process.pid, f.error
        ));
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
    })?;
    if outcome.changed {
        p.undo.push(Undo::Path(outcome.before.clone()));
    }
    if let Some(b) = outcome.backup {
        p.backups.push(b.to_string_lossy().into_owned());
    }
    report.path_removed = removed.into_inner();
    p.finish("path");

    // 6. php_hooks of every service that applies to this mode
    p.begin(PhpStep::Hooks, None);
    let root_s = win_path(root);
    for svc in state.resolved() {
        for hook in svc.php_hooks.iter().filter(|h| h.only.applies(mode)) {
            let in_hook = |e: CmdError| e.with_suffix(&format!(" in the {} php hook", svc.name));
            match hook.kind {
                HookKind::Rewrite => {
                    let Some(file) = &hook.file else {
                        return Err(CmdError::Manifest(format!(
                            "{}: rewrite hook has no file",
                            svc.name
                        )));
                    };
                    let o = php::hooks::apply_rewrite(file, &php_root_s, folder, backups)
                        .map_err(in_hook)?;
                    p.file(file, o.backup);
                }
                HookKind::Template => {
                    let (Some(t), Some(out)) = (&hook.template, &hook.output) else {
                        return Err(CmdError::Manifest(format!(
                            "{}: template hook needs template and output",
                            svc.name
                        )));
                    };
                    let o =
                        php::hooks::apply_template(t, out, &root_s, &win_path(&php_dir), backups)
                            .map_err(in_hook)?;
                    p.file(out, o.backup);
                }
            }
        }
    }
    p.finish("hooks");

    // 7. config, 8. laragon.ini mirror
    p.begin(PhpStep::Config, None);
    {
        let mut cfg = state.cfg_mut();
        let previous = cfg.versions.insert("php".into(), folder.to_string());
        if let Err(e) = config::save(&state.paths, &cfg) {
            match &previous {
                Some(v) => cfg.versions.insert("php".into(), v.clone()),
                None => cfg.versions.remove("php"),
            };
            return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
        }
        p.undo.push(Undo::Config(previous));
    }
    if mode == Mode::Laragon {
        match compat::laragon::mirror_version(root, "php", folder, backups) {
            Ok(Some(b)) => p.file(&compat::laragon::ini_path(root), Some(b)),
            Ok(None) => {}
            Err(e) => return Err(CmdError::Io(format!("cannot update laragon.ini: {e}"))),
        }
    }
    state.reload();
    p.finish("config");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppPaths, PilotlightJson};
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
        let cfg = PilotlightJson {
            root: root.path().to_string_lossy().into_owned(),
            versions: Default::default(),
            prefs: Default::default(),
            sites_php: Default::default(),
            site_procs: Default::default(),
            hidden_actions: Default::default(),
            schedules: Default::default(),
            profiles: Default::default(),
        };
        let state = AppState::new(paths, cfg);
        (root, home, state)
    }

    #[test]
    fn rejects_bad_folder_names_and_missing_exes() {
        let (root, _h, _s) = fixture();
        for bad in ["", "..", "a\\b", "a/b", "C:x"] {
            assert!(
                matches!(validate_folder(root.path(), bad), Err(CmdError::Invalid(_))),
                "{bad}"
            );
        }
        assert!(matches!(
            validate_folder(root.path(), "php-nope"),
            Err(CmdError::NotFound(_))
        ));
        assert!(matches!(
            validate_folder(root.path(), "php-bad"),
            Err(CmdError::Invalid(_))
        ));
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
            Ok(PathEditOutcome {
                before,
                after,
                changed: true,
                backup: None,
            })
        };
        let report = run_with(&state, "php-8.4.0-nts", &progress, &edit).unwrap();
        assert_eq!(
            *seen.borrow(),
            [
                PhpStep::Stopping,
                PhpStep::Killing,
                PhpStep::Path,
                PhpStep::Hooks,
                PhpStep::Config,
                PhpStep::Restarting,
                PhpStep::Done
            ]
        );
        assert_eq!(report.to, "php-8.4.0-nts");
        assert!(report.path_added.ends_with("bin\\php\\php-8.4.0-nts"));
        assert!(fake_path.borrow().starts_with(&report.path_added));
        // standalone: the template hook rendered its output, no laragon.ini was created
        let out = root.path().join("etc/pilotlight/apache-php.conf");
        assert!(std::fs::read_to_string(out)
            .unwrap()
            .contains("php-8.4.0-nts"));
        assert!(!root.path().join("usr").exists());
        assert_eq!(state.cfg().versions["php"], "php-8.4.0-nts");
        assert!(std::fs::read_to_string(home.path().join("pilotlight.json"))
            .unwrap()
            .contains("php-8.4.0-nts"));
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
        assert!(
            !home.path().join("pilotlight.json").exists(),
            "pilotlight.json written"
        );
    }

    #[test]
    fn failure_names_completed_steps() {
        let (_root, _home, state) = fixture();
        let edit = |_: &Path, _: &dyn Fn(&str) -> String| Err(CmdError::win32("registry exploded"));
        let e = run_with(&state, "php-8.4.0-nts", &|_| {}, &edit).unwrap_err();
        let msg = e.to_string();
        assert!(
            msg.contains("registry exploded")
                && msg.contains("stopping, killing")
                && msg.contains("nothing had been changed"),
            "{msg}"
        );
        assert!(
            !state.cfg().versions.contains_key("php"),
            "config untouched after a failed path step"
        );
    }

    #[test]
    fn a_late_failure_rolls_back_path_and_hook_files() {
        let (root, home, state) = fixture();
        let out = root.path().join("etc/pilotlight/apache-php.conf");
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        std::fs::write(&out, "OLD").unwrap();
        // pilotlight.json cannot be written (a folder is in the way): the config step fails after PATH and hooks
        std::fs::create_dir_all(home.path().join("pilotlight.json")).unwrap();
        const ORIGINAL: &str = r"C:\git\cmd;C:\x\bin\php\old";
        let path = RefCell::new(ORIGINAL.to_string());
        let edit = |_: &Path, f: &dyn Fn(&str) -> String| {
            let before = path.borrow().clone();
            let after = f(&before);
            *path.borrow_mut() = after.clone();
            Ok(PathEditOutcome {
                changed: before != after,
                before,
                after,
                backup: None,
            })
        };
        let e = run_with(&state, "php-8.4.0-nts", &|_| {}, &edit).unwrap_err();
        let msg = e.to_string();
        assert!(
            msg.contains("pilotlight.json") && msg.contains("every change was rolled back"),
            "{msg}"
        );
        assert_eq!(*path.borrow(), ORIGINAL, "PATH not restored");
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            "OLD",
            "hook output not restored"
        );
        assert!(!state.cfg().versions.contains_key("php"));
    }

    #[test]
    fn rollback_deletes_hook_output_that_did_not_exist_before() {
        let (root, home, state) = fixture();
        std::fs::create_dir_all(home.path().join("pilotlight.json")).unwrap();
        let edit = |_: &Path, f: &dyn Fn(&str) -> String| {
            let before = String::new();
            let after = f(&before);
            Ok(PathEditOutcome {
                changed: true,
                before,
                after,
                backup: None,
            })
        };
        assert!(run_with(&state, "php-8.4.0-nts", &|_| {}, &edit).is_err());
        assert!(
            !root.path().join("etc/pilotlight/apache-php.conf").exists(),
            "rendered output left behind"
        );
    }
}
