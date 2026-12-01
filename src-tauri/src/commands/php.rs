//! PHP versions, php.ini, and the Apache include that wires PHP in.

use std::path::PathBuf;

use tauri::{AppHandle, Emitter, Manager};

use crate::env::path_edit::php_entries;
use crate::error::{CmdError, CmdResult};
use crate::ops::{switch_php, win_path};
use crate::services::manifest::HookKind;
use crate::state::AppState;
use crate::types::*;
use crate::{compat, config, env, php};

use super::blocking;

/// The PHP folder to use for scripts and templates: the selected one if installed, else newest.
pub(super) fn current_php_dir(state: &AppState) -> Option<PathBuf> {
    let root = state.root();
    let installed = php::discover::discover(&root);
    let selected = state.cfg().versions.get("php").cloned();
    installed
        .iter()
        .find(|v| Some(&v.folder) == selected.as_ref())
        .or_else(|| installed.first())
        .map(|v| PathBuf::from(&v.path))
}

fn php_state(state: &AppState) -> PhpState {
    let root = state.root();
    let mode = config::detect_mode(&root);
    let php_root = win_path(&php::discover::php_root(&root));
    let ini_version = (mode == Mode::Laragon)
        .then(|| {
            compat::laragon::read_ini(&root).and_then(|c| compat::laragon::ini_version(&c, "php"))
        })
        .flatten();
    let mut hook_versions = Vec::new();
    for svc in state.resolved() {
        for hook in svc.php_hooks.iter().filter(|h| h.only.applies(mode)) {
            let file = match hook.kind {
                HookKind::Rewrite => hook.file.as_ref(),
                HookKind::Template => hook.output.as_ref(),
            };
            if let Some(file) = file {
                hook_versions.push(HookVersion {
                    file: file.to_string_lossy().into_owned(),
                    version: php::hooks::file_version(file, &php_root),
                });
            }
        }
    }
    let path_versions = env::read_user_path_value()
        .map(|p| php_entries(&p, &php_root))
        .unwrap_or_default();
    PhpState {
        versions: php::discover::discover(&root),
        selected: state.cfg().versions.get("php").cloned(),
        ini_version,
        hook_versions,
        path_versions,
    }
}

#[tauri::command]
pub async fn list_php_versions(app: AppHandle) -> CmdResult<PhpState> {
    blocking(app, |s| Ok(php_state(s))).await
}

/// Runs a PHP switch, emitting `php://progress` and `php://done`, and refreshes the tray.
/// Shared by the `switch_php` command and the tray menu.
pub fn switch_php_with_events(app: &AppHandle, folder: &str) -> CmdResult<PhpSwitchReport> {
    let state = app.state::<AppState>();
    let result = state.try_op().and_then(|_op| {
        let emit = |p: PhpProgress| {
            let _ = app.emit("php://progress", p);
        };
        switch_php::run(&state, folder, &emit)
    });
    let done = match &result {
        Ok(report) => PhpDone {
            ok: true,
            report: Some(report.clone()),
            error: None,
        },
        Err(e) => PhpDone {
            ok: false,
            report: None,
            error: Some(e.clone()),
        },
    };
    let _ = app.emit("php://done", done);
    crate::tray::refresh(app);
    result
}

#[tauri::command]
pub async fn switch_php(app: AppHandle, folder: String) -> CmdResult<PhpSwitchReport> {
    tauri::async_runtime::spawn_blocking(move || switch_php_with_events(&app, &folder))
        .await
        .map_err(|e| CmdError::Io(format!("background task failed: {e}")))?
}

/// `{root}\bin\php\<folder>` after checking the name is a plain folder that exists.
fn php_folder(state: &AppState, folder: &str) -> CmdResult<PathBuf> {
    switch_php::check_folder_name(folder)?;
    let dir = php::discover::php_root(&state.root()).join(folder);
    if !dir.join("php.exe").is_file() {
        return Err(CmdError::not_found(format!("no PHP in {}", dir.display())));
    }
    Ok(dir)
}

#[tauri::command]
pub async fn php_ini_info(app: AppHandle, folder: String) -> CmdResult<PhpIniInfo> {
    blocking(app, move |s| {
        Ok(php::ini::info(&php_folder(s, &folder)?, &folder))
    })
    .await
}

#[tauri::command]
pub async fn create_php_ini(
    app: AppHandle,
    folder: String,
    template: String,
) -> CmdResult<PhpIniInfo> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        let dir = php_folder(s, &folder)?;
        php::ini::create(&dir, &template)?;
        Ok(php::ini::info(&dir, &folder))
    })
    .await
}

#[tauri::command]
pub async fn set_php_extension(
    app: AppHandle,
    folder: String,
    name: String,
    enabled: bool,
) -> CmdResult<PhpIniInfo> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        let dir = php_folder(s, &folder)?;
        php::ini::toggle(&dir, &name, enabled, &s.paths.backups)?;
        Ok(php::ini::info(&dir, &folder))
    })
    .await
}

fn apache_paths(state: &AppState) -> (Option<PathBuf>, PathBuf) {
    let main_config = state
        .resolved()
        .into_iter()
        .find(|s| s.name == "apache")
        .and_then(|s| s.main_config);
    (
        main_config,
        php::apache_include::include_path(&state.root()),
    )
}

#[tauri::command]
pub async fn apache_include_status(app: AppHandle) -> CmdResult<ApacheIncludeStatus> {
    blocking(app, |state| {
        let (main, inc) = apache_paths(state);
        Ok(php::apache_include::status(main.as_deref(), &inc))
    })
    .await
}

#[tauri::command]
pub async fn ensure_apache_include(app: AppHandle) -> CmdResult<ApacheIncludeStatus> {
    blocking(app, ensure_apache_include_op).await
}

/// Adds the include line to Apache's main config and renders the standalone template hook(s).
/// Standalone mode only; takes the operation lock.
pub fn ensure_apache_include_op(state: &AppState) -> CmdResult<ApacheIncludeStatus> {
    let _op = state.try_op()?;
    let mode = state.mode();
    if mode == Mode::Laragon {
        return Err(CmdError::invalid("the Apache include is only used in standalone mode; Laragon manages its own Apache configuration"));
    }
    let (main, inc) = apache_paths(state);
    let main = main.ok_or_else(|| {
        CmdError::not_found("Apache is not available (no main config); check the apache manifest")
    })?;
    let (status, _backup) = php::apache_include::ensure(&main, &inc, &state.paths.backups)?;
    // the include target must exist: render the Apache template hook(s)
    let php_dir =
        current_php_dir(state).ok_or_else(|| CmdError::not_found("no PHP version is installed"))?;
    let root = win_path(&state.root());
    for svc in state.resolved().into_iter().filter(|s| s.name == "apache") {
        for hook in svc
            .php_hooks
            .iter()
            .filter(|h| h.kind == HookKind::Template && h.only.applies(mode))
        {
            if let (Some(t), Some(o)) = (&hook.template, &hook.output) {
                php::hooks::apply_template(t, o, &root, &win_path(&php_dir), &state.paths.backups)?;
            }
        }
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppPaths, PilotlightJson};

    fn apache_fixture(laragon: bool) -> (tempfile::TempDir, tempfile::TempDir, AppState) {
        let root = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let d = root.path().join("bin/php/php-8.4.0-nts");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("php.exe"), "").unwrap();
        std::fs::write(d.join("php-cgi.exe"), "").unwrap();
        let conf = root.path().join("bin/apache/httpd-2.4.0/conf");
        std::fs::create_dir_all(&conf).unwrap();
        std::fs::write(
            conf.join("httpd.conf"),
            "Listen 80
",
        )
        .unwrap();
        std::fs::create_dir_all(root.path().join("bin/apache/httpd-2.4.0/bin")).unwrap();
        if laragon {
            std::fs::create_dir_all(root.path().join("usr")).unwrap();
            std::fs::write(
                root.path().join("usr/laragon.ini"),
                "[php]
Version=php-8.4.0-nts
",
            )
            .unwrap();
        }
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
        (root, home, state)
    }

    #[test]
    fn apache_include_is_refused_in_laragon_mode_and_touches_nothing() {
        let (root, _h, state) = apache_fixture(true);
        let conf = root.path().join("bin/apache/httpd-2.4.0/conf/httpd.conf");
        let err = ensure_apache_include_op(&state).unwrap_err();
        assert!(matches!(err, CmdError::Invalid(_)), "{err:?}");
        assert_eq!(
            std::fs::read_to_string(conf).unwrap(),
            "Listen 80
"
        );
        assert!(!root.path().join("etc/pilotlight/apache-php.conf").exists());
    }

    #[test]
    fn apache_include_in_standalone_mode_renders_the_template() {
        let (root, _h, state) = apache_fixture(false);
        let st = ensure_apache_include_op(&state).unwrap();
        assert!(st.included);
        assert!(root.path().join("etc/pilotlight/apache-php.conf").is_file());
    }
}
