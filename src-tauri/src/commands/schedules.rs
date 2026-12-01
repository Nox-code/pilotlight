//! Schedules.

use tauri::{AppHandle, State};

use crate::error::{CmdError, CmdResult};
use crate::state::AppState;

use super::blocking;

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
