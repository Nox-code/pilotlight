//! The Nginx PHP pool, config files and Apache modules.

use tauri::AppHandle;

use crate::error::CmdResult;
use crate::types::*;

use super::blocking;

#[tauri::command]
pub async fn php_pool_state(app: AppHandle) -> CmdResult<PhpPoolState> {
    blocking(app, |s| Ok(crate::ops::php_pool::status(s))).await
}

/// Process count and requests per process for the PHP pool; restarts PHP (and Nginx) if running.
#[tauri::command]
pub async fn set_php_pool(
    app: AppHandle,
    processes: u32,
    max_requests: u32,
) -> CmdResult<PhpPoolState> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::php_pool::set(s, processes, max_requests)
    })
    .await
}

#[tauri::command]
pub async fn list_configs(app: AppHandle) -> CmdResult<Vec<ConfigFile>> {
    blocking(app, |s| Ok(crate::ops::configs::list(s))).await
}

#[tauri::command]
pub async fn read_config(app: AppHandle, id: String) -> CmdResult<ConfigText> {
    blocking(app, move |s| crate::ops::configs::read(s, &id)).await
}

/// Saves a config file: backup, syntax check, restart if running, roll back on failure.
#[tauri::command]
pub async fn save_config(
    app: AppHandle,
    id: String,
    text: String,
    modified: u64,
) -> CmdResult<ConfigSaveReport> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::configs::save(s, &id, &text, modified)
    })
    .await
}

#[tauri::command]
pub async fn apache_modules(app: AppHandle) -> CmdResult<ApacheModules> {
    blocking(app, crate::ops::configs::apache_modules).await
}

#[tauri::command]
pub async fn set_apache_module(
    app: AppHandle,
    name: String,
    enabled: bool,
) -> CmdResult<ConfigSaveReport> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::configs::set_apache_module(s, &name, enabled)
    })
    .await
}
