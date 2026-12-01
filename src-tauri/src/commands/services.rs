//! Services: start, stop, restart, versions, turning cache services on, and Nuke.

use tauri::{AppHandle, State};

use crate::error::{CmdError, CmdResult};
use crate::ops::{lifecycle, nuke as nuke_ops};
use crate::state::AppState;
use crate::types::*;

use super::blocking;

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
