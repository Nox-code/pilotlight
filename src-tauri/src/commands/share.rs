//! Sharing sites over a tunnel.

use tauri::AppHandle;

use crate::error::{CmdError, CmdResult};

use super::blocking;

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
