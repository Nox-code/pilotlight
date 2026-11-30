//! All #[tauri::command] handlers (every one returns Result<T, CmdError>). Long-running work is
//! `async` and runs the blocking op on the blocking pool.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use tauri::{AppHandle, Emitter, Manager, State};

use crate::env::path_edit::php_entries;
use crate::error::{CmdError, CmdResult};
use crate::ops::{lifecycle, nuke as nuke_ops, switch_php, win_path};
use crate::services::manifest::HookKind;
use crate::state::AppState;
use crate::types::*;
use crate::{compat, config, env, logs, php, scripts};

/// Runs `f` on the blocking pool with the managed [`AppState`].
async fn blocking<T, F>(app: AppHandle, f: F) -> CmdResult<T>
where
    T: Send + 'static,
    F: FnOnce(&AppState) -> CmdResult<T> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        f(&state)
    })
    .await
    .map_err(|e| CmdError::Io(format!("background task failed: {e}")))?
}

// ---- config -------------------------------------------------------------------------------

/// The frontend has painted with the right theme: show the window (first time only).
#[tauri::command]
pub fn frontend_ready(app: AppHandle) {
    crate::reveal_main(&app);
}

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> CmdResult<AppConfig> {
    Ok(config::to_wire(&state.paths, &state.cfg()))
}

/// Resets the MySQL root password (empty = none) and saves it as the MySQL login. Restarts MySQL.
#[tauri::command]
pub async fn reset_mysql_root_password(app: AppHandle, password: String) -> CmdResult<AppConfig> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::mysql::reset_root_password(s, &password)?;
        Ok(config::to_wire(&s.paths, &s.cfg()))
    })
    .await
}

/// Saves the Settings preferences and applies the theme to the window. Takes no op lock.
#[tauri::command]
pub fn set_prefs(
    app: AppHandle,
    state: State<'_, AppState>,
    mut prefs: config::Prefs,
) -> CmdResult<AppConfig> {
    if !crate::themes::list(&state.paths.themes)
        .themes
        .iter()
        .any(|t| t.id == prefs.theme)
    {
        return Err(CmdError::invalid(format!("unknown theme: {}", prefs.theme)));
    }
    prefs.sites_tld = prefs
        .sites_tld
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    crate::sites::validate_tld(&prefs.sites_tld).map_err(CmdError::invalid)?;
    prefs.sites_dir = prefs.sites_dir.trim().trim_matches('"').to_string();
    if !prefs.sites_dir.is_empty() && !Path::new(&prefs.sites_dir).is_dir() {
        return Err(CmdError::not_found(format!(
            "{} is not a folder",
            prefs.sites_dir
        )));
    }
    if !crate::ops::sites::TERMINALS.contains(&prefs.terminal.as_str()) {
        return Err(CmdError::invalid(format!(
            "unknown terminal: {}",
            prefs.terminal
        )));
    }
    if !crate::install::NODE_SOURCES.contains(&prefs.node_source.as_str()) {
        return Err(CmdError::invalid(format!(
            "unknown Node source: {}",
            prefs.node_source
        )));
    }
    prefs.notify_history = prefs.notify_history.min(config::MAX_NOTIFY_HISTORY);
    prefs.db_backup_keep = prefs.db_backup_keep.clamp(1, config::MAX_DB_BACKUP_KEEP);
    prefs.mysql_user = prefs.mysql_user.trim().to_string();
    if prefs.mysql_user.is_empty() {
        prefs.mysql_user = "root".to_string();
    }
    state
        .supervisor
        .set_kill_on_close(!prefs.keep_services_on_exit);
    if prefs.launch_at_login != state.cfg().prefs.launch_at_login {
        let exe = std::env::current_exe()
            .map_err(|e| CmdError::Io(format!("cannot find pilotlight.exe: {e}")))?;
        crate::util::autostart::set(prefs.launch_at_login, &exe, &state.paths.backups)?;
    }
    {
        let mut cfg = state.cfg_mut();
        prefs.tray_hint_shown |= cfg.prefs.tray_hint_shown;
        prefs.web_server = cfg.prefs.web_server.clone();
        prefs.php_processes = cfg.prefs.php_processes;
        prefs.php_max_requests = cfg.prefs.php_max_requests;
        let previous = std::mem::replace(&mut cfg.prefs, prefs);
        if let Err(e) = config::save(&state.paths, &cfg) {
            cfg.prefs = previous;
            return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
        }
    }
    if let Some(w) = app.get_webview_window("main") {
        crate::apply_window_theme(&w, &state.paths, &state.cfg().prefs);
    }
    Ok(config::to_wire(&state.paths, &state.cfg()))
}

#[tauri::command]
pub async fn set_root(app: AppHandle, root: String) -> CmdResult<AppConfig> {
    blocking(app, move |state| set_root_op(state, &root)).await
}

fn set_root_op(state: &AppState, root: &str) -> CmdResult<AppConfig> {
    let _op = state.try_op()?;
    let root = root.trim().trim_matches('"').to_string();
    if !config::validate_root(Path::new(&root)) {
        return Err(CmdError::invalid(format!(
            "{root} has no bin folder; choose the folder that contains bin\\"
        )));
    }
    if state
        .supervisor
        .statuses()
        .iter()
        .any(|s| !matches!(s.state, ServiceState::Stopped))
    {
        return Err(CmdError::invalid(
            "stop the running services before changing the root folder",
        ));
    }
    {
        let mut cfg = state.cfg_mut();
        let previous = cfg.root.clone();
        cfg.root = root;
        if let Err(e) = config::save(&state.paths, &cfg) {
            cfg.root = previous;
            return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
        }
    }
    state.reload();
    Ok(config::to_wire(&state.paths, &state.cfg()))
}

// ---- setup / installs -----------------------------------------------------------------------

#[tauri::command]
pub async fn setup_state(app: AppHandle) -> CmdResult<SetupState> {
    blocking(app, |s| Ok(crate::install::setup_state(s))).await
}

/// Creates a new stack folder (bin, www, data, etc, tmp) and makes it the root.
#[tauri::command]
pub async fn create_root(app: AppHandle, root: String) -> CmdResult<AppConfig> {
    blocking(app, move |s| {
        let p = crate::install::create_root(&root)?;
        set_root_op(s, &p.to_string_lossy())
    })
    .await
}

#[tauri::command]
pub async fn list_available(
    app: AppHandle,
    tool: Tool,
    refresh: Option<bool>,
) -> CmdResult<Vec<AvailableVersion>> {
    blocking(app, move |s| {
        crate::install::list_available(s, tool, refresh.unwrap_or(false))
    })
    .await
}

/// Downloads and sets up a tool, streaming `install://progress`. One install at a time; takes no
/// op lock (downloads take minutes).
#[tauri::command]
pub async fn install_tool(
    app: AppHandle,
    tool: Tool,
    version: Option<String>,
) -> CmdResult<InstallReport> {
    let emitter = app.clone();
    blocking(app, move |s| {
        crate::install::install(s, tool, version, &|p| {
            let _ = emitter.emit("install://progress", p);
        })
    })
    .await
}

/// Newer releases of what the stack has (Setup's "available" badges). Never fails: a catalog
/// that cannot be reached is skipped.
#[tauri::command]
pub async fn check_updates(app: AppHandle, refresh: Option<bool>) -> CmdResult<Vec<ToolUpdate>> {
    blocking(app, move |s| {
        Ok(crate::install::check_updates(s, refresh.unwrap_or(false)))
    })
    .await
}

/// Replaces a single-copy tool with its newest release (backup first), streaming
/// `install://progress` like an install.
#[tauri::command]
pub async fn update_tool(app: AppHandle, tool: Tool) -> CmdResult<InstallReport> {
    let emitter = app.clone();
    blocking(app, move |s| {
        crate::install::update(s, tool, &|p| {
            let _ = emitter.emit("install://progress", p);
        })
    })
    .await
}

/// The CA bundle's state; with `force`, checks it against curl.se now (replacing it, backup
/// first, when curl.se has a newer one).
#[tauri::command]
pub async fn check_cacert(app: AppHandle, force: Option<bool>) -> CmdResult<CacertStatus> {
    use crate::install::CacertCheck;
    blocking(app, move |s| {
        crate::install::check_cacert(
            s,
            if force.unwrap_or(false) {
                CacertCheck::Now
            } else {
                CacertCheck::Status
            },
        )
    })
    .await
}

/// Opens the Windows file picker for a zip; `None` when cancelled.
#[tauri::command]
pub async fn pick_zip(title: String) -> CmdResult<Option<String>> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::util::win::pick_file(&title, "Zip archives", "*.zip")
            .map(|p| p.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| CmdError::Io(format!("file picker failed: {e}")))
}

/// Installs a zip the user downloaded (MySQL, or any PHP/Apache/Node/MariaDB build), streaming
/// `install://progress`.
#[tauri::command]
pub async fn install_from_zip(
    app: AppHandle,
    tool: Tool,
    path: String,
) -> CmdResult<InstallReport> {
    let emitter = app.clone();
    blocking(app, move |s| {
        crate::install::install_from_zip(s, tool, Path::new(path.trim().trim_matches('"')), &|p| {
            let _ = emitter.emit("install://progress", p);
        })
    })
    .await
}

#[tauri::command]
pub fn cancel_install() {
    crate::install::cancel();
}

/// Puts Pilotlight's copy of a tool on the user PATH (backup first).
#[tauri::command]
pub async fn add_tool_to_path(app: AppHandle, tool: Tool) -> CmdResult<SetupState> {
    blocking(app, move |s| {
        crate::install::add_to_path(s, tool)?;
        Ok(crate::install::setup_state(s))
    })
    .await
}

#[tauri::command]
pub async fn set_node_version(app: AppHandle, folder: String) -> CmdResult<NodeVersionReport> {
    blocking(app, move |s| {
        let path = crate::install::set_node_version(s, &folder, &crate::ops::real_path_edit)?;
        Ok(NodeVersionReport {
            setup: crate::install::setup_state(s),
            path,
        })
    })
    .await
}

// ---- services -----------------------------------------------------------------------------

#[tauri::command]
pub async fn list_services(app: AppHandle) -> CmdResult<Vec<ServiceInfo>> {
    blocking(app, |state| {
        Ok(state.reload().into_iter().map(|e| e.info).collect())
    })
    .await
}

#[tauri::command]
pub fn get_statuses(state: State<'_, AppState>) -> CmdResult<Vec<ServiceStatus>> {
    Ok(state.supervisor.statuses())
}

#[tauri::command]
pub async fn start_service(app: AppHandle, name: String) -> CmdResult<ServiceStatus> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        lifecycle::start(s, &name)
    })
    .await
}

#[tauri::command]
pub async fn stop_service(app: AppHandle, name: String) -> CmdResult<ServiceStatus> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        lifecycle::stop(s, &name)
    })
    .await
}

#[tauri::command]
pub async fn restart_service(app: AppHandle, name: String) -> CmdResult<ServiceStatus> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        lifecycle::restart(s, &name)
    })
    .await
}

#[tauri::command]
pub async fn start_all(app: AppHandle) -> CmdResult<ActionReport> {
    blocking(app, |s| {
        let _op = s.try_op()?;
        Ok(lifecycle::start_all(s))
    })
    .await
}

#[tauri::command]
pub async fn stop_all(app: AppHandle) -> CmdResult<ActionReport> {
    blocking(app, |s| {
        let _op = s.try_op()?;
        Ok(lifecycle::stop_all(s))
    })
    .await
}

#[tauri::command]
pub async fn restart_all(app: AppHandle) -> CmdResult<ActionReport> {
    blocking(app, |s| {
        let _op = s.try_op()?;
        Ok(lifecycle::restart_all(s))
    })
    .await
}

#[tauri::command]
pub async fn set_service_version(
    app: AppHandle,
    name: String,
    folder: String,
) -> CmdResult<ServiceVersionReport> {
    blocking(app, move |state| {
        let _op = state.try_op()?;
        lifecycle::set_service_version(state, &name, &folder, &crate::ops::real_path_edit)
    })
    .await
}

#[tauri::command]
pub async fn stop_os_service(app: AppHandle, name: String) -> CmdResult<()> {
    blocking(app, move |s| lifecycle::stop_os_service(s, &name)).await
}

// ---- PHP ----------------------------------------------------------------------------------

/// The PHP folder to use for scripts and templates: the selected one if installed, else newest.
fn current_php_dir(state: &AppState) -> Option<PathBuf> {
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

// ---- php.ini ------------------------------------------------------------------------------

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

// ---- nuke ---------------------------------------------------------------------------------

#[tauri::command]
pub async fn preview_nuke(app: AppHandle) -> CmdResult<NukePreview> {
    blocking(app, nuke_ops::preview).await
}

#[tauri::command]
pub async fn nuke(app: AppHandle, clean_path: bool) -> CmdResult<NukeReport> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        nuke_ops::run(s, clean_path)
    })
    .await
}

// ---- logs / scripts -----------------------------------------------------------------------

#[tauri::command]
pub async fn read_log(
    app: AppHandle,
    source_id: String,
    offset: Option<u64>,
    max_bytes: Option<u64>,
) -> CmdResult<LogChunk> {
    blocking(app, move |state| {
        let mut sources: Vec<LogSource> = state
            .entries()
            .into_iter()
            .flat_map(|e| e.info.logs)
            .collect();
        if source_id.starts_with("site:") {
            sources.extend(crate::ops::sites::log_sources(state));
        }
        if source_id.starts_with("proc:") {
            sources.extend(crate::ops::site_procs::log_sources(state));
        }
        if source_id.starts_with("sched:") {
            sources.extend(crate::schedule::log_sources(state));
        }
        if source_id.starts_with("share:") {
            sources.extend(crate::ops::share::log_sources(state));
        }
        let src = logs::resolve_source(&sources, &source_id)?;
        logs::read_chunk(
            Path::new(&src.path),
            offset,
            max_bytes.map(|m| m.min(logs::MAX_CHUNK_BYTES)),
        )
    })
    .await
}

#[tauri::command]
pub fn list_scripts(state: State<'_, AppState>) -> CmdResult<Vec<ScriptInfo>> {
    Ok(scripts::discover(&state.paths.scripts))
}

#[tauri::command]
pub async fn run_script(app: AppHandle, name: String) -> CmdResult<ScriptResult> {
    blocking(app, move |s| {
        let php_dir = current_php_dir(s);
        scripts::run(
            &name,
            &s.paths.scripts,
            &s.paths.logs,
            &s.root(),
            php_dir.as_deref(),
        )
    })
    .await
}

// ---- sites --------------------------------------------------------------------------------

#[tauri::command]
pub async fn list_sites(app: AppHandle) -> CmdResult<SitesState> {
    blocking(app, |s| Ok(crate::ops::sites::status(s))).await
}

/// Writes vhosts and the hosts block (one UAC prompt when hosts changes) and restarts Apache.
#[tauri::command]
pub async fn apply_sites(app: AppHandle) -> CmdResult<SitesApplyReport> {
    blocking(app, |s| {
        let _op = s.try_op()?;
        crate::ops::sites::apply(s)
    })
    .await
}

#[tauri::command]
pub async fn set_site_php(
    app: AppHandle,
    name: String,
    folder: Option<String>,
) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::sites::set_php(s, &name, folder.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn add_site_proc(
    app: AppHandle,
    site: String,
    label: String,
    command: String,
    with_start_all: bool,
) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        crate::ops::site_procs::add(s, &site, &label, &command, with_start_all)?;
        Ok(crate::ops::sites::status(s))
    })
    .await
}

#[tauri::command]
pub async fn remove_site_proc(app: AppHandle, site: String, id: String) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::site_procs::remove(s, &site, &id)?;
        Ok(crate::ops::sites::status(s))
    })
    .await
}

#[tauri::command]
pub async fn set_site_proc_start_all(
    app: AppHandle,
    site: String,
    id: String,
    on: bool,
) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        crate::ops::site_procs::set_with_start_all(s, &site, &id, on)?;
        Ok(crate::ops::sites::status(s))
    })
    .await
}

/// Runs `php artisan <line>` in a Laravel site (captured output). Takes no op lock: artisan
/// does not touch the stack, and migrations can take a while.
#[tauri::command]
pub async fn run_artisan(app: AppHandle, site: String, line: String) -> CmdResult<ArtisanResult> {
    blocking(app, move |s| {
        crate::ops::artisan::run(s, &site, &crate::ops::artisan::split_args(&line))
    })
    .await
}

/// Points the site's APP_URL at its Pilotlight domain (.env backed up first).
#[tauri::command]
pub async fn fix_app_url(app: AppHandle, site: String) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        let domain = crate::ops::sites::found(s)
            .into_iter()
            .find(|f| f.name == site)
            .map(|f| f.domain)
            .ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
        crate::ops::artisan::fix_app_url(
            s,
            &site,
            &format!("{}://{domain}", crate::ops::sites::scheme(s)),
        )?;
        Ok(crate::ops::sites::status(s))
    })
    .await
}

/// Serves the sites with `apache` or `nginx` (stops the old side, writes the new side's site
/// files, starts it when the old one was running).
#[tauri::command]
pub async fn set_web_server(app: AppHandle, server: String) -> CmdResult<WebServerReport> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        let (state, warnings) = crate::ops::sites::set_web_server(s, &server)?;
        Ok(WebServerReport { state, warnings })
    })
    .await
}

// ---- PHP pool (Nginx) and config files -------------------------------------------------------

#[tauri::command]
pub async fn php_pool_state(app: AppHandle) -> CmdResult<PhpPoolState> {
    blocking(app, |s| Ok(crate::ops::php_pool::status(s))).await
}

/// Process count and requests per process for the PHP pool; restarts PHP (and Nginx) if running.
#[tauri::command]
pub async fn set_php_pool(
    app: AppHandle,
    processes: u32,
    max_requests: u32,
) -> CmdResult<PhpPoolState> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::php_pool::set(s, processes, max_requests)
    })
    .await
}

#[tauri::command]
pub async fn list_configs(app: AppHandle) -> CmdResult<Vec<ConfigFile>> {
    blocking(app, |s| Ok(crate::ops::configs::list(s))).await
}

#[tauri::command]
pub async fn read_config(app: AppHandle, id: String) -> CmdResult<ConfigText> {
    blocking(app, move |s| crate::ops::configs::read(s, &id)).await
}

/// Saves a config file: backup, syntax check, restart if running, roll back on failure.
#[tauri::command]
pub async fn save_config(
    app: AppHandle,
    id: String,
    text: String,
    modified: u64,
) -> CmdResult<ConfigSaveReport> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::configs::save(s, &id, &text, modified)
    })
    .await
}

#[tauri::command]
pub async fn apache_modules(app: AppHandle) -> CmdResult<ApacheModules> {
    blocking(app, crate::ops::configs::apache_modules).await
}

#[tauri::command]
pub async fn set_apache_module(
    app: AppHandle,
    name: String,
    enabled: bool,
) -> CmdResult<ConfigSaveReport> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::configs::set_apache_module(s, &name, enabled)
    })
    .await
}

/// HTTPS for sites on/off. Turning it on may show Windows' "install this certificate?" prompt.
#[tauri::command]
pub async fn set_sites_https(app: AppHandle, on: bool) -> CmdResult<SitesState> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::sites::set_https(s, on)
    })
    .await
}

#[tauri::command]
pub async fn untrust_pilotlight_ca(app: AppHandle) -> CmdResult<SitesState> {
    blocking(app, |s| {
        let _op = s.try_op()?;
        crate::ops::sites::untrust_ca(s)
    })
    .await
}

#[tauri::command]
pub async fn open_site(app: AppHandle, name: String) -> CmdResult<()> {
    blocking(app, move |s| crate::ops::sites::open(s, &name)).await
}

#[tauri::command]
pub async fn open_terminal(app: AppHandle, cwd: Option<String>) -> CmdResult<()> {
    blocking(app, move |s| {
        crate::ops::sites::open_terminal(s, cwd.as_deref())
    })
    .await
}

// ---- open_path ----------------------------------------------------------------------------

/// What `open_path` is willing to do with a target.
#[derive(Debug, PartialEq, Eq)]
pub enum OpenKind {
    Url,
    Dir,
    File,
}

/// Only `http://127.0.0.1[:port][/path]` and `http://localhost[:port][/path]` URLs, existing
/// directories and existing files. `exists` is injectable for tests: `(is_dir, is_file)`.
pub fn classify_target(target: &str, exists: &dyn Fn(&str) -> (bool, bool)) -> CmdResult<OpenKind> {
    let t = target.trim();
    if t.is_empty() || t.chars().any(char::is_control) {
        return Err(CmdError::invalid("empty or malformed target"));
    }
    if let Some(rest) = t.strip_prefix("http://") {
        let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..host_end];
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        let host_ok = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1";
        let port_ok = port.is_none_or(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        let safe = t
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$'()*+,;=%".contains(&b));
        return if host_ok && port_ok && safe {
            Ok(OpenKind::Url)
        } else {
            Err(CmdError::invalid(
                "only http://127.0.0.1 and http://localhost URLs can be opened",
            ))
        };
    }
    if t.contains("://") {
        return Err(CmdError::invalid(
            "only local folders, files and http://127.0.0.1 / http://localhost URLs can be opened",
        ));
    }
    match exists(t) {
        (true, _) => Ok(OpenKind::Dir),
        (_, true) => Ok(OpenKind::File),
        _ => Err(CmdError::not_found(format!("{t} does not exist"))),
    }
}

#[tauri::command]
pub async fn open_path(target: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || open_path_blocking(&target))
        .await
        .map_err(|e| CmdError::Io(format!("background task failed: {e}")))?
}

fn open_path_blocking(target: &str) -> CmdResult<()> {
    let kind = classify_target(target, &|p| {
        let p = Path::new(p);
        (p.is_dir(), p.is_file())
    })?;
    let t = target.trim();
    let sysroot =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let mut cmd = std::process::Command::new(sysroot.join("explorer.exe"));
    match kind {
        // explorer parses its own command line: the quotes must reach it verbatim
        OpenKind::File => cmd.raw_arg(format!("/select,\"{t}\"")),
        OpenKind::Dir | OpenKind::Url => cmd.arg(t),
    };
    if crate::util::sandbox::intercept(&cmd) {
        return Ok(());
    }
    cmd.spawn()
        .map_err(|e| CmdError::win32(format!("cannot open {t}: {e}")))?;
    Ok(())
}

/// Pilotlight's own pages on GitHub. Unlike [`open_path`], the page never supplies the URL: it can only
/// pick one of these, so a link in the UI can't be turned into "open any website".
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectPage {
    Home,
    Releases,
    NewIssue,
}

/// The URL for a [`ProjectPage`] (pure). The repository comes from Cargo.toml's `repository`.
pub fn project_page_url(page: ProjectPage) -> String {
    let repo = env!("CARGO_PKG_REPOSITORY").trim_end_matches('/');
    match page {
        ProjectPage::Home => repo.to_string(),
        ProjectPage::Releases => format!("{repo}/releases"),
        ProjectPage::NewIssue => format!("{repo}/issues/new/choose"),
    }
}

#[tauri::command]
pub async fn open_project_page(page: ProjectPage) -> CmdResult<()> {
    open_in_browser(&project_page_url(page))
}

/// Sites the user guide (docs/) links to. Help opens a guide's web link only when its host is one of
/// these, so the command can't be used to open any website. A test checks every link in docs/.
const DOC_LINK_HOSTS: &[&str] = &["github.com", "mailpit.axllent.org"];

/// Whether Help may open `url` (pure): https, a host from [`DOC_LINK_HOSTS`], and on github.com only
/// Pilotlight's own repository. No user info, no port, only URL-safe characters.
pub fn doc_link_allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    if !url
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$'()*+,;=%".contains(&b))
    {
        return false;
    }
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(host_end);
    if host.contains(['@', ':']) || !DOC_LINK_HOSTS.iter().any(|h| host.eq_ignore_ascii_case(h)) {
        return false;
    }
    if host.eq_ignore_ascii_case("github.com") {
        let repo = env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://github.com");
        return path == repo
            || path.starts_with(&format!("{repo}/"))
            || path.starts_with(&format!("{repo}#"));
    }
    true
}

/// Opens a web link from the user guide in the browser (see [`doc_link_allowed`]).
#[tauri::command]
pub async fn open_doc_link(url: String) -> CmdResult<()> {
    if !doc_link_allowed(&url) {
        return Err(CmdError::invalid(format!(
            "Help can't open {url}: it isn't one of the user guide's sites"
        )));
    }
    open_in_browser(&url)
}

/// Hands an https URL to Windows, which opens it in the default browser (recorded in sandbox mode).
fn open_in_browser(url: &str) -> CmdResult<()> {
    let sysroot =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let mut cmd = std::process::Command::new(sysroot.join("explorer.exe"));
    cmd.arg(url);
    if crate::util::sandbox::intercept(&cmd) {
        return Ok(());
    }
    cmd.spawn()
        .map_err(|e| CmdError::win32(format!("cannot open {url}: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppPaths, PilotlightJson};

    #[test]
    fn project_pages_are_fixed_github_urls() {
        assert_eq!(
            project_page_url(ProjectPage::Home),
            "https://github.com/Nox-code/pilotlight"
        );
        assert_eq!(
            project_page_url(ProjectPage::Releases),
            "https://github.com/Nox-code/pilotlight/releases"
        );
        assert_eq!(
            project_page_url(ProjectPage::NewIssue),
            "https://github.com/Nox-code/pilotlight/issues/new/choose"
        );
        assert!(serde_json::from_str::<ProjectPage>("\"https://evil.example\"").is_err());
        assert_eq!(
            serde_json::from_str::<ProjectPage>("\"newIssue\"").unwrap(),
            ProjectPage::NewIssue
        );
    }

    #[test]
    fn doc_links_only_open_the_guides_sites() {
        for ok in [
            "https://mailpit.axllent.org",
            "https://mailpit.axllent.org/docs/",
            "https://github.com/Nox-code/pilotlight",
            "https://github.com/Nox-code/pilotlight/releases",
            "https://GitHub.com/Nox-code/pilotlight/blob/main/docs/reference.md#updating",
        ] {
            assert!(doc_link_allowed(ok), "{ok}");
        }
        for bad in [
            "http://mailpit.axllent.org",
            "https://evil.example",
            "https://mailpit.axllent.org.evil.example/",
            "https://evil.example@mailpit.axllent.org/",
            "https://mailpit.axllent.org:8443/",
            "https://github.com/someone-else/repo",
            "https://github.com/Nox-code/pilotlight-fake",
            "https://mailpit.axllent.org/a b",
            "file:///C:/Windows/notepad.exe",
            "",
        ] {
            assert!(!doc_link_allowed(bad), "{bad}");
        }
    }

    /// Every web link in the user guide must open from Help: a new site in docs/ goes in DOC_LINK_HOSTS.
    #[test]
    fn every_web_link_in_the_guide_is_allowed() {
        let docs = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("docs");
        let mut checked = 0;
        for entry in std::fs::read_dir(&docs).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "md") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for (i, _) in text.match_indices("](https://") {
                let url = &text[i + 2..];
                let url = &url[..url.find(')').unwrap()];
                assert!(
                    doc_link_allowed(url),
                    "{}: Help can't open {url}",
                    path.display()
                );
                checked += 1;
            }
        }
        assert!(checked >= 2, "found only {checked} web links in docs/");
    }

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

    fn fs(p: &str) -> (bool, bool) {
        match p {
            "C:\\dir" => (true, false),
            "C:\\dir\\a.log" => (false, true),
            _ => (false, false),
        }
    }

    #[test]
    fn open_path_allows_only_local_targets() {
        assert_eq!(
            classify_target("http://127.0.0.1:8025/", &fs).unwrap(),
            OpenKind::Url
        );
        assert_eq!(
            classify_target("http://localhost", &fs).unwrap(),
            OpenKind::Url
        );
        assert_eq!(
            classify_target("http://localhost:80/x?y=1", &fs).unwrap(),
            OpenKind::Url
        );
        assert_eq!(classify_target("C:\\dir", &fs).unwrap(), OpenKind::Dir);
        assert_eq!(
            classify_target("C:\\dir\\a.log", &fs).unwrap(),
            OpenKind::File
        );
        for bad in [
            "http://evil.com",
            "http://localhost.evil.com/",
            "http://127.0.0.1.evil.com/",
            "http://localhost:80@evil.com/",
            "https://localhost/",
            "file:///C:/Windows/notepad.exe",
            "ms-msdt:/id",
            "http://127.0.0.1:80/a b",
            "http://localhost:/x",
            "",
            "C:\\nope",
        ] {
            assert!(classify_target(bad, &fs).is_err(), "{bad} must be refused");
        }
    }
}

// ---- new site -----------------------------------------------------------------------------

/// The Mail page: Mailpit, each PHP's mail() route, each site's MAIL_* settings.
#[tauri::command]
pub async fn mail_state(app: AppHandle) -> CmdResult<MailState> {
    blocking(app, |s| Ok(crate::ops::mail::status(s))).await
}

/// Unread mail in Mailpit for the sidebar badge (`None` when it isn't running).
#[tauri::command]
pub async fn mail_unread(app: AppHandle) -> CmdResult<Option<u32>> {
    blocking(app, |s| Ok(crate::ops::mail::unread(s))).await
}

/// Points php.ini of these PHP folders (all when empty) at Mailpit.
#[tauri::command]
pub async fn fix_php_mail(app: AppHandle, folders: Vec<String>) -> CmdResult<MailFixReport> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::mail::fix_php(s, &folders)
    })
    .await
}

/// Points a site's .env at Mailpit.
#[tauri::command]
pub async fn fix_site_mail(app: AppHandle, site: String) -> CmdResult<MailFixReport> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::mail::fix_site(s, &site)
    })
    .await
}

/// The Databases page: server status, databases with sizes, and which sites use which.
#[tauri::command]
pub async fn list_databases(app: AppHandle, engine: Option<DbEngine>) -> CmdResult<DatabasesState> {
    blocking(app, move |s| {
        Ok(crate::ops::databases::status(s, engine.unwrap_or_default()))
    })
    .await
}

#[tauri::command]
pub async fn create_database(
    app: AppHandle,
    engine: Option<DbEngine>,
    name: String,
) -> CmdResult<DatabasesState> {
    let engine = engine.unwrap_or_default();
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::create(s, engine, &name)?;
        Ok(crate::ops::databases::status(s, engine))
    })
    .await
}

/// Creates the database a site's .env names, on the server its DB_CONNECTION says. Returns
/// the database's name.
#[tauri::command]
pub async fn create_site_database(app: AppHandle, site: String) -> CmdResult<String> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::create_for_site(s, &site)
    })
    .await
}

/// Drops a database; `confirm` is its name typed again. Optionally backs it up first.
#[tauri::command]
pub async fn drop_database(
    app: AppHandle,
    engine: Option<DbEngine>,
    name: String,
    confirm: String,
    backup_first: bool,
) -> CmdResult<Option<DbBackup>> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::drop_db(s, engine.unwrap_or_default(), &name, &confirm, backup_first)
    })
    .await
}

#[tauri::command]
pub async fn backup_database(
    app: AppHandle,
    engine: Option<DbEngine>,
    name: String,
) -> CmdResult<DbBackup> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::backup(s, engine.unwrap_or_default(), &name)
    })
    .await
}

/// Restores a backup from `backups\db` (by file name) on the server it came from, dumping
/// the current database first unless `backup_first` is off.
#[tauri::command]
pub async fn restore_database_backup(
    app: AppHandle,
    file: String,
    backup_first: bool,
) -> CmdResult<crate::types::RestoreResult> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::restore(s, &file, backup_first)
    })
    .await
}

#[tauri::command]
pub async fn delete_database_backup(
    app: AppHandle,
    file: String,
) -> CmdResult<Vec<crate::types::DbBackupFile>> {
    blocking(app, move |s| {
        crate::ops::databases::delete_backup(s, &file)?;
        Ok(crate::ops::databases::list_backups(s))
    })
    .await
}

/// Turns automatic database backups on (adds or resumes their schedule).
#[tauri::command]
pub async fn enable_database_backups(app: AppHandle) -> CmdResult<crate::types::SchedulesState> {
    blocking(app, |s| {
        crate::schedule::enable_db_backups(s)?;
        Ok(crate::schedule::list(s))
    })
    .await
}

// ---- sharing ---------------------------------------------------------------------------------

#[tauri::command]
pub async fn list_shares(app: AppHandle) -> CmdResult<crate::types::SharesState> {
    blocking(app, |s| Ok(crate::ops::share::list(s))).await
}

/// What is checked before `site` is shared through `provider`.
#[tauri::command]
pub async fn share_checks(
    app: AppHandle,
    site: String,
    provider: crate::ops::share::Provider,
) -> CmdResult<Vec<crate::types::ShareCheck>> {
    blocking(app, move |s| crate::ops::share::checks(s, &site, provider)).await
}

#[tauri::command]
pub async fn start_share(
    app: AppHandle,
    site: String,
    provider: crate::ops::share::Provider,
) -> CmdResult<crate::types::SharesState> {
    blocking(app, move |s| {
        crate::ops::share::start(s, &site, provider)?;
        Ok(crate::ops::share::list(s))
    })
    .await
}

#[tauri::command]
pub async fn stop_share(app: AppHandle, site: String) -> CmdResult<crate::types::SharesState> {
    blocking(app, move |s| {
        crate::ops::share::stop(s, &site);
        Ok(crate::ops::share::list(s))
    })
    .await
}

/// Makes a Laravel site trust the tunnel as a proxy (backup first). Returns what changed.
#[tauri::command]
pub async fn fix_share_trust_proxies(app: AppHandle, site: String) -> CmdResult<String> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::share::fix_trust_proxies(s, &site)
    })
    .await
}

/// A QR code of `text` as an SVG document.
#[tauri::command]
pub fn qr_svg(text: String) -> CmdResult<String> {
    crate::util::qr::svg(&text).map_err(CmdError::invalid)
}

/// Starts Pilotlight's MySQL (or PostgreSQL) and waits until it answers.
#[tauri::command]
pub async fn start_database_server(app: AppHandle, engine: Option<DbEngine>) -> CmdResult<()> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::start_server(s, engine.unwrap_or_default())
    })
    .await
}

#[tauri::command]
pub async fn open_heidisql(app: AppHandle, database: Option<String>) -> CmdResult<()> {
    blocking(app, move |s| {
        crate::ops::databases::open_heidisql(s, database.as_deref())
    })
    .await
}

/// Opens Adminer in the browser on a server (logged in to Pilotlight's own servers).
#[tauri::command]
pub async fn open_adminer(
    app: AppHandle,
    engine: Option<DbEngine>,
    database: Option<String>,
) -> CmdResult<()> {
    blocking(app, move |s| {
        crate::ops::databases::open_adminer(s, engine.unwrap_or_default(), database.as_deref())
    })
    .await
}

/// Opens DBeaver with a temporary connection to a server.
#[tauri::command]
pub async fn open_dbeaver(
    app: AppHandle,
    engine: Option<DbEngine>,
    database: Option<String>,
) -> CmdResult<()> {
    blocking(app, move |s| {
        crate::ops::databases::open_dbeaver(s, engine.unwrap_or_default(), database.as_deref())
    })
    .await
}

/// What the new site wizard can offer here (PHP, extensions, Composer, Node, MySQL, network).
#[tauri::command]
pub async fn new_site_preflight(app: AppHandle) -> CmdResult<NewSiteEnv> {
    blocking(app, |s| Ok(crate::ops::new_site::preflight(s))).await
}

#[tauri::command]
pub async fn check_site_name(app: AppHandle, name: String) -> CmdResult<NewSiteCheck> {
    blocking(app, move |s| Ok(crate::ops::new_site::check_name(s, &name))).await
}

/// Creates a site, streaming `sites://new-site` progress. Takes no op lock (Composer can take
/// minutes); only one creation runs at a time.
#[tauri::command]
pub async fn create_site(app: AppHandle, request: NewSiteRequest) -> CmdResult<NewSiteReport> {
    let emitter = app.clone();
    blocking(app, move |s| {
        crate::ops::new_site::create(s, &request, &|p| {
            let _ = emitter.emit("sites://new-site", p);
        })
    })
    .await
}

#[tauri::command]
pub fn cancel_new_site() {
    crate::ops::new_site::cancel();
}
// ---- actions ------------------------------------------------------------------------------

#[tauri::command]
pub async fn list_actions(app: AppHandle) -> CmdResult<Vec<ActionInfo>> {
    blocking(app, |s| {
        let _ = std::fs::create_dir_all(&s.paths.actions); // so Open folder works
        Ok(crate::actions::store::list(
            &s.paths.actions,
            &s.cfg().hidden_actions,
        ))
    })
    .await
}

/// The actions offered on a site, a service, or globally (neither given).
#[tauri::command]
pub async fn action_offers(
    app: AppHandle,
    site: Option<String>,
    service: Option<String>,
) -> CmdResult<Vec<ActionOffer>> {
    blocking(app, move |s| {
        crate::actions::run::offers(s, &crate::actions::run::Target { site, service })
    })
    .await
}

/// Site actions for every site at once (the command palette).
#[tauri::command]
pub async fn site_action_offers(app: AppHandle) -> CmdResult<Vec<(String, Vec<ActionOffer>)>> {
    blocking(app, |s| {
        Ok(crate::ops::sites::found(s)
            .into_iter()
            .filter_map(|f| {
                crate::actions::run::offers(
                    s,
                    &crate::actions::run::Target {
                        site: Some(f.name.clone()),
                        service: None,
                    },
                )
                .ok()
                .map(|o| (f.name, o))
            })
            .collect())
    })
    .await
}

#[tauri::command]
pub async fn save_action(
    app: AppHandle,
    id: String,
    def: crate::actions::ActionDef,
    previous: Option<String>,
) -> CmdResult<Vec<ActionInfo>> {
    blocking(app, move |s| {
        crate::actions::store::save(
            &s.paths.actions,
            &s.paths.backups,
            &id,
            &def,
            previous.as_deref(),
        )?;
        Ok(crate::actions::store::list(
            &s.paths.actions,
            &s.cfg().hidden_actions,
        ))
    })
    .await
}

#[tauri::command]
pub async fn delete_action(app: AppHandle, id: String) -> CmdResult<Vec<ActionInfo>> {
    blocking(app, move |s| {
        crate::actions::store::delete(&s.paths.actions, &s.paths.backups, &id)?;
        Ok(crate::actions::store::list(
            &s.paths.actions,
            &s.cfg().hidden_actions,
        ))
    })
    .await
}

#[tauri::command]
pub async fn set_action_hidden(
    app: AppHandle,
    id: String,
    hidden: bool,
) -> CmdResult<Vec<ActionInfo>> {
    blocking(app, move |s| {
        {
            let mut cfg = s.cfg_mut();
            let before = cfg.hidden_actions.clone();
            cfg.hidden_actions.retain(|h| h != &id);
            if hidden {
                cfg.hidden_actions.push(id.clone());
            }
            if let Err(e) = config::save(&s.paths, &cfg) {
                cfg.hidden_actions = before;
                return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
            }
        }
        Ok(crate::actions::store::list(
            &s.paths.actions,
            &s.cfg().hidden_actions,
        ))
    })
    .await
}

/// TOML text of a definition (preview, copy to share).
#[tauri::command]
pub fn action_to_toml(def: crate::actions::ActionDef) -> CmdResult<String> {
    crate::actions::to_toml(&def).map_err(CmdError::Io)
}

/// A definition from TOML text (paste to import, the TOML tab), plus its validation problems.
#[tauri::command]
pub fn action_from_toml(text: String) -> CmdResult<(crate::actions::ActionDef, Vec<String>)> {
    let def = crate::actions::from_toml(&text).map_err(CmdError::invalid)?;
    let problems = crate::actions::validate(&def);
    Ok((def, problems))
}

#[tauri::command]
pub fn validate_action(def: crate::actions::ActionDef) -> Vec<String> {
    crate::actions::validate(&def)
}

/// Runs an action, streaming `actions://progress`. No op lock: service steps take it briefly.
#[tauri::command]
pub async fn run_action(
    app: AppHandle,
    id: String,
    site: Option<String>,
    service: Option<String>,
    inputs: std::collections::HashMap<String, String>,
    run_id: String,
) -> CmdResult<ActionRunReport> {
    let emitter = app.clone();
    blocking(app, move |s| {
        crate::actions::run::run(
            s,
            &id,
            &crate::actions::run::Target { site, service },
            &inputs,
            &run_id,
            &|p| {
                let _ = emitter.emit("actions://progress", p);
            },
        )
    })
    .await
}

#[tauri::command]
pub fn cancel_action(run_id: String) {
    crate::actions::run::cancel(&run_id);
}
// ---- schedules ----------------------------------------------------------------------------------

#[tauri::command]
pub async fn list_schedules(app: AppHandle) -> CmdResult<crate::types::SchedulesState> {
    blocking(app, |s| Ok(crate::schedule::list(s))).await
}

#[tauri::command]
pub fn preview_schedule_when(when: crate::schedule::When) -> crate::types::WhenPreview {
    crate::schedule::preview(&when)
}

#[tauri::command]
pub async fn save_schedule(
    app: AppHandle,
    def: crate::schedule::ScheduleDef,
) -> CmdResult<crate::types::SchedulesState> {
    blocking(app, move |s| {
        crate::schedule::save(s, def)?;
        Ok(crate::schedule::list(s))
    })
    .await
}

#[tauri::command]
pub async fn delete_schedule(
    app: AppHandle,
    id: String,
) -> CmdResult<crate::types::SchedulesState> {
    blocking(app, move |s| {
        crate::schedule::delete(s, &id)?;
        Ok(crate::schedule::list(s))
    })
    .await
}

#[tauri::command]
pub async fn set_schedule_paused(
    app: AppHandle,
    id: String,
    paused: bool,
) -> CmdResult<crate::types::SchedulesState> {
    blocking(app, move |s| {
        crate::schedule::set_paused(s, &id, paused)?;
        Ok(crate::schedule::list(s))
    })
    .await
}

/// Starts a run now (in the background; `schedules://changed` follows).
#[tauri::command]
pub async fn run_schedule_now(
    app: AppHandle,
    id: String,
) -> CmdResult<crate::types::SchedulesState> {
    let handle = app.clone();
    blocking(app, move |s| {
        let def = crate::schedule::get(s, &id)?;
        if let Some(p) = crate::schedule::problem(s, &def) {
            return Err(CmdError::invalid(p));
        }
        let start = s.scheduler.begin_manual(
            &def,
            crate::util::fs::now_ms() as i64,
            &crate::schedule::dir(s),
        )?;
        crate::schedule::runner::launch(&handle, start);
        Ok(crate::schedule::list(s))
    })
    .await
}

#[tauri::command]
pub fn cancel_schedule_run(state: State<'_, AppState>, id: String) -> bool {
    state.scheduler.cancel(&id)
}

#[tauri::command]
pub async fn schedule_history(
    app: AppHandle,
    id: String,
) -> CmdResult<Vec<crate::types::RunRecord>> {
    blocking(app, move |s| {
        Ok(s.scheduler.history(&crate::schedule::dir(s), &id))
    })
    .await
}

#[tauri::command]
pub async fn schedule_presets(
    app: AppHandle,
    site: String,
) -> CmdResult<Vec<crate::types::SchedulePreset>> {
    blocking(app, move |s| crate::schedule::presets(s, &site)).await
}

#[tauri::command]
pub async fn import_cronical(
    app: AppHandle,
    lines: Vec<u32>,
) -> CmdResult<crate::types::SchedulesState> {
    blocking(app, move |s| {
        crate::schedule::cronical::import(s, &lines)?;
        Ok(crate::schedule::list(s))
    })
    .await
}

#[tauri::command]
pub async fn stop_cronical(app: AppHandle) -> CmdResult<crate::types::SchedulesState> {
    blocking(app, |s| {
        crate::schedule::cronical::stop(s)?;
        Ok(crate::schedule::list(s))
    })
    .await
}

// ---- profiles -------------------------------------------------------------------------------

#[tauri::command]
pub async fn list_profiles(app: AppHandle) -> CmdResult<ProfilesState> {
    blocking(app, |s| Ok(crate::ops::profiles::list(s))).await
}

/// Saves the stack as it is now: a new profile, or over `id`.
#[tauri::command]
pub async fn save_profile(
    app: AppHandle,
    id: Option<String>,
    name: String,
    start: Vec<String>,
) -> CmdResult<ProfilesState> {
    let handle = app.clone();
    let r = blocking(app, move |s| {
        crate::ops::profiles::save(s, id.as_deref(), &name, &start)
    })
    .await;
    crate::tray::refresh(&handle);
    r
}

#[tauri::command]
pub async fn rename_profile(app: AppHandle, id: String, name: String) -> CmdResult<ProfilesState> {
    let handle = app.clone();
    let r = blocking(app, move |s| crate::ops::profiles::rename(s, &id, &name)).await;
    crate::tray::refresh(&handle);
    r
}

#[tauri::command]
pub async fn delete_profile(app: AppHandle, id: String) -> CmdResult<ProfilesState> {
    let handle = app.clone();
    let r = blocking(app, move |s| crate::ops::profiles::delete(s, &id)).await;
    crate::tray::refresh(&handle);
    r
}

/// Switches to a profile, emitting `profiles://switched`, and refreshes the tray. Shared by the
/// `apply_profile` command and the tray menu.
pub fn apply_profile_with_events(app: &AppHandle, id: &str) -> CmdResult<ProfileReport> {
    let state = app.state::<AppState>();
    let name = state
        .cfg()
        .profiles
        .iter()
        .find(|p| p.id == id)
        .map_or_else(|| id.to_string(), |p| p.name.clone());
    let result = state
        .try_op()
        .and_then(|_op| crate::ops::profiles::apply(&state, id));
    let done = match &result {
        Ok(report) => ProfileDone {
            ok: true,
            name,
            report: Some(report.clone()),
            error: None,
        },
        Err(e) => ProfileDone {
            ok: false,
            name,
            report: None,
            error: Some(e.clone()),
        },
    };
    let _ = app.emit("profiles://switched", done);
    crate::tray::refresh(app);
    result
}

#[tauri::command]
pub async fn apply_profile(app: AppHandle, id: String) -> CmdResult<ProfileReport> {
    tauri::async_runtime::spawn_blocking(move || apply_profile_with_events(&app, &id))
        .await
        .map_err(|e| CmdError::Io(format!("background task failed: {e}")))?
}

// ---- Redis for sites ------------------------------------------------------------------------

#[tauri::command]
pub async fn site_redis(app: AppHandle, site: String) -> CmdResult<SiteRedis> {
    blocking(app, move |s| crate::ops::redis::site_status(s, &site)).await
}

/// Points a site's .env at Pilotlight's Redis (and its cache, when `cache`), backup first.
#[tauri::command]
pub async fn fix_site_redis(app: AppHandle, site: String, cache: bool) -> CmdResult<SiteRedisFix> {
    blocking(app, move |s| {
        let (state, notes) = crate::ops::redis::fix_site(s, &site, cache)?;
        Ok(SiteRedisFix { state, notes })
    })
    .await
}

/// Turns a cache service (Redis, Memcached) on in its manifest (backup first). The web-server
/// services follow the Sites page's choice instead.
#[tauri::command]
pub async fn enable_service(app: AppHandle, name: String) -> CmdResult<()> {
    blocking(app, move |s| {
        if !["redis", "memcached"].contains(&name.as_str()) {
            return Err(CmdError::invalid(format!(
                "{name} is not turned on this way"
            )));
        }
        crate::install::post::enable_service(
            &s.paths.services.join(format!("{name}.toml")),
            &s.paths.backups,
        )?;
        s.reload();
        Ok(())
    })
    .await
}

// ---- themes ---------------------------------------------------------------------------------

#[tauri::command]
pub async fn list_themes(app: AppHandle) -> CmdResult<ThemesState> {
    blocking(app, |s| {
        // so "Themes folder" has something to open
        let _ = std::fs::create_dir_all(&s.paths.themes);
        Ok(crate::themes::list(&s.paths.themes))
    })
    .await
}

/// Asks for a theme file (.json) and copies it into the themes folder after checking it.
/// `None` when the user cancelled; else the new theme's id.
#[tauri::command]
pub async fn import_theme(app: AppHandle) -> CmdResult<Option<String>> {
    blocking(app, |s| {
        match crate::util::win::pick_file(
            "Import a Pilotlight theme",
            "Pilotlight themes (*.json)",
            "*.json",
        ) {
            Some(p) => crate::themes::import(&s.paths.themes, &p).map(Some),
            None => Ok(None),
        }
    })
    .await
}

/// Writes a copy of theme `id` into the themes folder, to edit or share; returns its path.
#[tauri::command]
pub async fn copy_theme(app: AppHandle, id: String) -> CmdResult<String> {
    blocking(app, move |s| {
        crate::themes::copy(&s.paths.themes, &id).map(|p| p.to_string_lossy().into_owned())
    })
    .await
}
