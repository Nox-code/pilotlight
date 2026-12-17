//! Certificates: PHP's CA bundle and the certificates added to it (see `install::cabundle`).

use tauri::AppHandle;

use crate::error::{CmdError, CmdResult};
use crate::install::cabundle;
use crate::types::*;

use super::blocking;

#[tauri::command]
pub async fn certificates_state(app: AppHandle) -> CmdResult<CertificatesState> {
    blocking(app, |s| Ok(cabundle::state(s))).await
}

/// Adds the certificates in pasted PEM text.
#[tauri::command]
pub async fn add_certificate_text(app: AppHandle, pem: String) -> CmdResult<CertAddReport> {
    blocking(app, move |s| cabundle::add(s, pem.as_bytes())).await
}

/// Opens the Windows file picker for a certificate and adds what it holds; `None` when cancelled.
#[tauri::command]
pub async fn add_certificate_file(app: AppHandle) -> CmdResult<Option<CertAddReport>> {
    let picked = tauri::async_runtime::spawn_blocking(|| {
        crate::util::win::pick_file(
            "Choose a certificate",
            "Certificates (*.pem, *.crt, *.cer)",
            "*.pem;*.crt;*.cer",
        )
    })
    .await
    .map_err(|e| CmdError::Io(format!("file picker failed: {e}")))?;
    let Some(path) = picked else {
        return Ok(None);
    };
    blocking(app, move |s| {
        let bytes = std::fs::read(&path)
            .map_err(|e| CmdError::Io(format!("cannot read {}: {e}", path.display())))?;
        cabundle::add(s, &bytes).map(Some)
    })
    .await
}

#[tauri::command]
pub async fn remove_certificate(app: AppHandle, file: String) -> CmdResult<CertificatesState> {
    blocking(app, move |s| cabundle::remove(s, &file)).await
}

/// Adds Pilotlight's local site CA, so PHP's curl trusts the stack's HTTPS sites.
#[tauri::command]
pub async fn add_site_ca_to_bundle(app: AppHandle) -> CmdResult<CertificatesState> {
    blocking(app, cabundle::add_site_ca).await
}
