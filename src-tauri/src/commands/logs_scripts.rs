//! Service logs and PowerShell scripts.

use std::path::Path;

use tauri::{AppHandle, State};

use crate::error::CmdResult;
use crate::state::AppState;
use crate::types::*;
use crate::{logs, scripts};

use super::blocking;
use super::php::current_php_dir;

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
        if source_id.starts_with("pilotlight:") {
            sources.extend(crate::util::applog::log_sources(&state.paths.home));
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

/// Pilotlight's own log (and its rotated copy, when there is one), for the Logs page.
#[tauri::command]
pub fn app_log_sources(state: State<'_, AppState>) -> CmdResult<Vec<LogSource>> {
    Ok(crate::util::applog::log_sources(&state.paths.home))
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
