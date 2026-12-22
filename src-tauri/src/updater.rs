//! In-app updates through tauri-plugin-updater: find a newer signed release on GitHub and install it.
//!
//! The endpoint (the newest published release's `latest.json`) and the public key are in
//! tauri.conf.json under `plugins.updater`. The Release workflow signs every installer with the
//! matching private key, and nothing is installed unless its signature checks out.
//!
//! Installing goes download → signature check → stop the stack the way quitting does → installer.
//! A failed download or a bad signature therefore leaves Pilotlight and its services running.
//!
//! Sandbox mode never touches the network: `PILOTLIGHT_SANDBOX_UPDATE=<version>` makes a check find
//! that version, and installing it is recorded as a launch of `pilotlight-update <version>`.

use std::sync::atomic::{AtomicBool, Ordering};
use ts_rs::TS;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

use crate::error::{CmdError, CmdResult};
use crate::state::AppState;

const SANDBOX_VAR: &str = "PILOTLIGHT_SANDBOX_UPDATE";
/// Event with an [`UpdateProgress`] payload while an update downloads.
pub const PROGRESS_EVENT: &str = "update://progress";

/// A newer version than the running one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current: String,
    /// The release notes, as written on the GitHub release.
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

static INSTALLING: AtomicBool = AtomicBool::new(false);

/// The update sandbox mode pretends to find, from `PILOTLIGHT_SANDBOX_UPDATE` (pure apart from the env).
fn sandbox_offer(current: &str) -> Option<UpdateInfo> {
    let version = std::env::var(SANDBOX_VAR).ok()?.trim().to_string();
    (!version.is_empty()).then(|| UpdateInfo {
        version,
        current: current.to_string(),
        notes: Some("A sandbox update.".into()),
    })
}

fn failed(what: &str, e: impl std::fmt::Display) -> CmdError {
    CmdError::Io(format!("{what}: {e}"))
}

fn updater(app: &AppHandle) -> CmdResult<tauri_plugin_updater::Updater> {
    app.updater_builder()
        .build()
        .map_err(|e| failed("cannot set up the updater", e))
}

/// The newer version on GitHub, if there is one.
#[tauri::command]
pub async fn check_update(app: AppHandle) -> CmdResult<Option<UpdateInfo>> {
    let current = app.package_info().version.to_string();
    if crate::util::sandbox::active() {
        return Ok(sandbox_offer(&current));
    }
    let found = updater(&app)?
        .check()
        .await
        .map_err(|e| failed("cannot check for updates", e))?;
    Ok(found.map(|u| UpdateInfo {
        version: u.version,
        current: u.current_version,
        notes: u.body,
    }))
}

/// Installs `version`, the one a check found. On success the installer closes Pilotlight and opens
/// the new version, so this only returns on failure, with Pilotlight still running.
#[tauri::command]
pub async fn install_update(app: AppHandle, version: String) -> CmdResult<()> {
    if INSTALLING.swap(true, Ordering::SeqCst) {
        return Err(CmdError::Busy(
            "an update is already being installed".into(),
        ));
    }
    let result = install(&app, &version).await;
    INSTALLING.store(false, Ordering::SeqCst);
    result
}

async fn install(app: &AppHandle, version: &str) -> CmdResult<()> {
    if crate::util::sandbox::active() {
        // recorded, never started: the sandbox is on
        crate::util::cmd::launch("pilotlight-update")
            .arg(version)
            .open()?;
        return Ok(());
    }
    let update = updater(app)?
        .check()
        .await
        .map_err(|e| failed("cannot check for updates", e))?
        .ok_or_else(|| CmdError::not_found("no update is available any more"))?;
    if update.version != version {
        return Err(CmdError::invalid(format!(
            "the update on offer is now {}, not {version}: check again",
            update.version
        )));
    }

    let events = app.clone();
    let mut downloaded = 0u64;
    let bytes = update
        .download(
            move |chunk, total| {
                downloaded += chunk as u64;
                let _ = events.emit(PROGRESS_EVENT, UpdateProgress { downloaded, total });
            },
            || {},
        )
        .await
        .map_err(|e| failed("cannot download the update", e))?;
    update.verify(&bytes).map_err(|e| {
        failed(
            "the update's signature doesn't match, so it wasn't installed",
            e,
        )
    })?;

    // Only now, with a verified package in hand, stop the stack as quitting would.
    let stopping = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::prepare_exit(&stopping.state::<AppState>())
    })
    .await
    .map_err(|e| failed("background task failed", e))?;
    update
        .install(bytes)
        .map_err(|e| failed("cannot start the installer", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_offers_the_version_in_its_variable() {
        // no other test reads PILOTLIGHT_SANDBOX_UPDATE
        std::env::set_var(SANDBOX_VAR, " 9.9.9 ");
        assert_eq!(
            sandbox_offer("0.38.0").map(|u| (u.version, u.current)),
            Some(("9.9.9".into(), "0.38.0".into()))
        );
        std::env::set_var(SANDBOX_VAR, "  ");
        assert_eq!(sandbox_offer("0.38.0"), None);
        std::env::remove_var(SANDBOX_VAR);
        assert_eq!(sandbox_offer("0.38.0"), None);
    }
}
