//! The new site wizard.

use tauri::{AppHandle, Emitter};

use crate::error::CmdResult;
use crate::types::*;

use super::blocking;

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
