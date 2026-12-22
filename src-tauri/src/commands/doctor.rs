//! The Doctor page.

use tauri::AppHandle;

use crate::error::CmdResult;
use crate::types::DoctorReport;

use super::blocking;

/// Checks the whole setup. Changes nothing.
#[tauri::command]
pub async fn run_doctor(app: AppHandle) -> CmdResult<DoctorReport> {
    blocking(app, |s| Ok(crate::ops::doctor::run(s))).await
}
