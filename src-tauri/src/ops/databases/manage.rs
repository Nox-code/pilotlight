//! Creating and dropping databases, and starting their server.

use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::error::{CmdError, CmdResult};
use crate::ops::postgres::{self};
use crate::ops::{lifecycle, mysql, sites as site_ops};
use crate::state::AppState;
use crate::types::{DbBackup, DbEngine};

use super::*;

/// Creates an empty database (utf8mb4 on MySQL, UTF-8 on PostgreSQL).
pub fn create(state: &AppState, engine: DbEngine, name: &str) -> CmdResult<()> {
    let name = name.trim();
    validate_new_name(engine, name).map_err(CmdError::invalid)?;
    let conn = connect(state, engine)?;
    if conn
        .existing()?
        .iter()
        .any(|d| d.eq_ignore_ascii_case(name))
    {
        return Err(CmdError::invalid(format!(
            "a database named {name} already exists"
        )));
    }
    conn.create(name)
}

/// Creates the database a site's .env names (DB_DATABASE) on the server its DB_CONNECTION
/// says, if it is missing.
pub fn create_for_site(state: &AppState, site: &str) -> CmdResult<String> {
    let f = site_ops::found(state)
        .into_iter()
        .find(|f| f.name == site)
        .ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
    let (engine, db, host, port) = site_db_env(&f.path).ok_or_else(|| {
        CmdError::invalid(format!(
            "{}'s .env does not use a MySQL or PostgreSQL database with a DB_DATABASE",
            f.domain
        ))
    })?;
    let conn = connect(state, engine)?;
    if let Some(p) = site_db_problem(engine, &host, port, conn.port()) {
        return Err(CmdError::invalid(format!("{}: {p}", f.domain)));
    }
    if conn.existing()?.iter().any(|d| d.eq_ignore_ascii_case(&db)) {
        return Ok(db);
    }
    if db.contains(['`', '"']) || db.chars().any(char::is_control) || db.chars().count() > 63 {
        return Err(CmdError::invalid(format!(
            "DB_DATABASE {db:?} is not a name Pilotlight will create"
        )));
    }
    conn.create(&db)?;
    Ok(db)
}

/// Drops a database. `confirm` must be its name typed again. With `backup_first` a dump is
/// made first, and nothing is dropped if the dump fails.
pub fn drop_db(
    state: &AppState,
    engine: DbEngine,
    name: &str,
    confirm: &str,
    backup_first: bool,
) -> CmdResult<Option<DbBackup>> {
    if confirm != name {
        return Err(CmdError::invalid("type the database's name to confirm"));
    }
    if is_system(engine, name) {
        return Err(CmdError::invalid(format!(
            "{name} is a system database; Pilotlight never drops it"
        )));
    }
    let conn = connect(state, engine)?;
    if !conn.existing()?.iter().any(|d| d == name) {
        return Err(CmdError::not_found(format!("no database named {name}")));
    }
    let backup = if backup_first {
        Some(backup_with(
            state,
            &conn,
            name,
            BackupKind::BeforeDrop,
            &AtomicBool::new(false),
            DUMP_TIMEOUT,
        )?)
    } else {
        None
    };
    conn.drop(name)?;
    Ok(backup)
}

/// Starts Pilotlight's database service and waits until it answers.
pub fn start_server(state: &AppState, engine: DbEngine) -> CmdResult<()> {
    match engine {
        DbEngine::Mysql => {
            let svc = state.service(mysql::SERVICE)?;
            lifecycle::start(state, mysql::SERVICE)?;
            mysql::wait_running(
                state,
                Duration::from_millis(svc.start_timeout_ms.max(10_000) + 5_000),
            )
        }
        DbEngine::Postgresql => postgres::start_server(state),
    }
}
