//! Profiles.

use tauri::{AppHandle, Emitter, Manager};

use crate::error::{CmdError, CmdResult};
use crate::state::AppState;
use crate::types::*;

use super::blocking;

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
