//! Themes.

use tauri::AppHandle;

use crate::error::CmdResult;
use crate::types::*;

use super::blocking;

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
