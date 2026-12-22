//! Settings: the stack folder, preferences and the MySQL root password.

use std::path::Path;

use tauri::{AppHandle, Manager, State};

use crate::config;
use crate::error::{CmdError, CmdResult};
use crate::state::AppState;
use crate::types::*;

use super::blocking;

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

/// Saves changed preferences and applies the theme to the window. Takes no op lock.
///
/// `patch` holds only the fields to change: the stored preferences are read under the same lock that
/// writes them, so a page holding an older copy can't put back values another page or command changed
/// since (the MySQL login after a root password reset, HTTPS, the backups to keep...).
#[tauri::command]
pub fn set_prefs(
    app: AppHandle,
    state: State<'_, AppState>,
    patch: serde_json::Value,
) -> CmdResult<AppConfig> {
    {
        let mut cfg = state.cfg_mut();
        let mut prefs = config::merge_prefs(&cfg.prefs, &patch).map_err(CmdError::invalid)?;
        normalize_prefs(&state, &mut prefs)?;
        config::keep_owned_prefs(&cfg.prefs, &mut prefs);
        if prefs.launch_at_login != cfg.prefs.launch_at_login {
            let exe = std::env::current_exe()
                .map_err(|e| CmdError::Io(format!("cannot find pilotlight.exe: {e}")))?;
            crate::util::autostart::set(prefs.launch_at_login, &exe, &state.paths.backups)?;
        }
        state
            .supervisor
            .set_kill_on_close(!prefs.keep_services_on_exit);
        let previous = std::mem::replace(&mut cfg.prefs, prefs);
        if let Err(e) = config::save(&state.paths, &cfg) {
            state
                .supervisor
                .set_kill_on_close(!previous.keep_services_on_exit);
            cfg.prefs = previous;
            return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
        }
    }
    if let Err(e) = crate::agent::server::sync(&app) {
        // don't leave the switch on with nothing listening
        let mut cfg = state.cfg_mut();
        cfg.prefs.agent_access = false;
        let _ = config::save(&state.paths, &cfg);
        return Err(CmdError::Io(format!("cannot start agent access: {e}")));
    }
    if let Some(w) = app.get_webview_window("main") {
        crate::apply_window_theme(&w, &state.paths, &state.cfg().prefs);
    }
    Ok(config::to_wire(&state.paths, &state.cfg()))
}

/// Checks and tidies merged preferences (trimmed names, known ids, clamped numbers). Must not read
/// the config: the caller holds its write lock.
fn normalize_prefs(state: &AppState, prefs: &mut config::Prefs) -> CmdResult<()> {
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
    Ok(())
}

#[tauri::command]
pub async fn set_root(app: AppHandle, root: String) -> CmdResult<AppConfig> {
    blocking(app, move |state| set_root_op(state, &root)).await
}

pub(super) fn set_root_op(state: &AppState, root: &str) -> CmdResult<AppConfig> {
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
