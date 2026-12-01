//! Databases: create, drop, back up and restore, the server, and the database tools.

use tauri::AppHandle;

use crate::error::CmdResult;
use crate::types::*;

use super::blocking;

/// The Databases page: server status, databases with sizes, and which sites use which.
#[tauri::command]
pub async fn list_databases(app: AppHandle, engine: Option<DbEngine>) -> CmdResult<DatabasesState> {
    blocking(app, move |s| {
        Ok(crate::ops::databases::status(s, engine.unwrap_or_default()))
    })
    .await
}

#[tauri::command]
pub async fn create_database(
    app: AppHandle,
    engine: Option<DbEngine>,
    name: String,
) -> CmdResult<DatabasesState> {
    let engine = engine.unwrap_or_default();
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::create(s, engine, &name)?;
        Ok(crate::ops::databases::status(s, engine))
    })
    .await
}

/// Creates the database a site's .env names, on the server its DB_CONNECTION says. Returns
/// the database's name.
#[tauri::command]
pub async fn create_site_database(app: AppHandle, site: String) -> CmdResult<String> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::create_for_site(s, &site)
    })
    .await
}

/// Drops a database; `confirm` is its name typed again. Optionally backs it up first.
#[tauri::command]
pub async fn drop_database(
    app: AppHandle,
    engine: Option<DbEngine>,
    name: String,
    confirm: String,
    backup_first: bool,
) -> CmdResult<Option<DbBackup>> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::drop_db(s, engine.unwrap_or_default(), &name, &confirm, backup_first)
    })
    .await
}

#[tauri::command]
pub async fn backup_database(
    app: AppHandle,
    engine: Option<DbEngine>,
    name: String,
) -> CmdResult<DbBackup> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::backup(s, engine.unwrap_or_default(), &name)
    })
    .await
}

/// Restores a backup from `backups\db` (by file name) on the server it came from, dumping
/// the current database first unless `backup_first` is off.
#[tauri::command]
pub async fn restore_database_backup(
    app: AppHandle,
    file: String,
    backup_first: bool,
) -> CmdResult<crate::types::RestoreResult> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::restore(s, &file, backup_first)
    })
    .await
}

#[tauri::command]
pub async fn delete_database_backup(
    app: AppHandle,
    file: String,
) -> CmdResult<Vec<crate::types::DbBackupFile>> {
    blocking(app, move |s| {
        crate::ops::databases::delete_backup(s, &file)?;
        Ok(crate::ops::databases::list_backups(s))
    })
    .await
}

/// Turns automatic database backups on (adds or resumes their schedule).
#[tauri::command]
pub async fn enable_database_backups(app: AppHandle) -> CmdResult<crate::types::SchedulesState> {
    blocking(app, |s| {
        crate::schedule::enable_db_backups(s)?;
        Ok(crate::schedule::list(s))
    })
    .await
}

/// Starts Pilotlight's MySQL (or PostgreSQL) and waits until it answers.
#[tauri::command]
pub async fn start_database_server(app: AppHandle, engine: Option<DbEngine>) -> CmdResult<()> {
    blocking(app, move |s| {
        let _op = s.try_op()?;
        crate::ops::databases::start_server(s, engine.unwrap_or_default())
    })
    .await
}

#[tauri::command]
pub async fn open_heidisql(app: AppHandle, database: Option<String>) -> CmdResult<()> {
    blocking(app, move |s| {
        crate::ops::databases::open_heidisql(s, database.as_deref())
    })
    .await
}

/// Opens Adminer in the browser on a server (logged in to Pilotlight's own servers).
#[tauri::command]
pub async fn open_adminer(
    app: AppHandle,
    engine: Option<DbEngine>,
    database: Option<String>,
) -> CmdResult<()> {
    blocking(app, move |s| {
        crate::ops::databases::open_adminer(s, engine.unwrap_or_default(), database.as_deref())
    })
    .await
}

/// Opens DBeaver with a temporary connection to a server.
#[tauri::command]
pub async fn open_dbeaver(
    app: AppHandle,
    engine: Option<DbEngine>,
    database: Option<String>,
) -> CmdResult<()> {
    blocking(app, move |s| {
        crate::ops::databases::open_dbeaver(s, engine.unwrap_or_default(), database.as_deref())
    })
    .await
}
