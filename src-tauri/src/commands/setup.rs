//! Setup: tool installs and updates, the CA bundle, zips, PATH and the Node version.

use std::path::Path;

use tauri::{AppHandle, Emitter};

use crate::error::{CmdError, CmdResult};
use crate::types::*;

use super::blocking;
use super::config::set_root_op;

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

/// Moves an unused version folder of a tool to the Recycle Bin (see `install::remove`) and returns
/// the refreshed Setup state.
#[tauri::command]
pub async fn delete_tool_version(
    app: AppHandle,
    tool: Tool,
    folder: String,
) -> CmdResult<SetupState> {
    let handle = app.clone();
    let st = blocking(app, move |s| {
        crate::install::remove::delete_version(s, tool, &folder)?;
        Ok(crate::install::setup_state(s))
    })
    .await?;
    if tool == Tool::Php {
        crate::tray::refresh(&handle);
    }
    Ok(st)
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
