//! Redis for sites.

use tauri::AppHandle;

use crate::error::CmdResult;
use crate::types::*;

use super::blocking;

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
