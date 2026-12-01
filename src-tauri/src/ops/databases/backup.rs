//! Backups: their names, the backups folder, making one and restoring one.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::error::{CmdError, CmdResult};
use crate::ops::postgres::{self};
use crate::ops::win_path;
use crate::state::AppState;
use crate::types::{DbBackup, DbBackupFile, DbEngine, RestoreResult};

use super::*;

pub fn backups_dir(state: &AppState) -> PathBuf {
    state.paths.backups.join("db")
}

/// Why a backup was made; it is part of the file name, so the list and the automatic clean-up
/// can tell them apart. Only automatic ones are ever deleted by Pilotlight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupKind {
    Manual,
    Auto,
    BeforeRestore,
    BeforeDrop,
}

impl BackupKind {
    pub(super) const ALL: [BackupKind; 4] = [
        BackupKind::Manual,
        BackupKind::Auto,
        BackupKind::BeforeRestore,
        BackupKind::BeforeDrop,
    ];

    fn suffix(self) -> &'static str {
        match self {
            BackupKind::Manual => "",
            BackupKind::Auto => "-auto",
            BackupKind::BeforeRestore => "-before-restore",
            BackupKind::BeforeDrop => "-before-drop",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            BackupKind::Manual => "manual",
            BackupKind::Auto => "auto",
            BackupKind::BeforeRestore => "beforeRestore",
            BackupKind::BeforeDrop => "beforeDrop",
        }
    }
}

/// The file extension per server: PostgreSQL's dumps are `.pg.sql`, so a restore knows which
/// server to feed without opening the file.
pub(super) fn backup_ext(engine: DbEngine) -> &'static str {
    match engine {
        DbEngine::Mysql => ".sql",
        DbEngine::Postgresql => ".pg.sql",
    }
}

/// A backup file name: `<db>-<date>-<time>[-<n>]<kind>.sql` (`.pg.sql` for PostgreSQL), with
/// characters Windows refuses replaced. Pure.
pub fn backup_name(engine: DbEngine, db: &str, date: &str, time: &str, kind: BackupKind) -> String {
    let safe: String = db
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '$') {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!(
        "{safe}-{date}-{time}{}{}",
        kind.suffix(),
        backup_ext(engine)
    )
}

/// The parts of a [`backup_name`]: (server, database as written in the name, `YYYY-MM-DD`,
/// `HHMMSS`, kind). None for files Pilotlight did not name. Pure.
pub fn parse_backup_name(file: &str) -> Option<(DbEngine, String, String, String, BackupKind)> {
    let (engine, stem) = match file.strip_suffix(".pg.sql") {
        Some(s) => (DbEngine::Postgresql, s),
        None => (DbEngine::Mysql, file.strip_suffix(".sql")?),
    };
    let (stem, kind) = BackupKind::ALL[1..]
        .iter()
        .find_map(|k| stem.strip_suffix(k.suffix()).map(|s| (s, *k)))
        .unwrap_or((stem, BackupKind::Manual));
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    // a `-<n>` added when two backups landed in the same second
    let stem = match stem.rsplit_once('-') {
        Some((head, n))
            if (1..=3).contains(&n.len())
                && n.bytes().all(|b| b.is_ascii_digit())
                && head.rsplit_once('-').is_some_and(|(_, t)| digits(t, 6)) =>
        {
            head
        }
        _ => stem,
    };
    let mut parts = stem.rsplitn(5, '-');
    let (time, day, month, year, db) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    if !(digits(time, 6) && digits(day, 2) && digits(month, 2) && digits(year, 4)) || db.is_empty()
    {
        return None;
    }
    Some((
        engine,
        db.to_string(),
        format!("{year}-{month}-{day}"),
        time.to_string(),
        kind,
    ))
}

/// The database a `mysqldump --databases` file creates, from its first lines. Pure.
pub fn dump_database(head: &str) -> Option<String> {
    let line = head.lines().find(|l| l.starts_with("CREATE DATABASE "))?;
    let rest = &line[line.find('`')? + 1..];
    let mut name = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '`' {
            if chars.peek() == Some(&'`') {
                chars.next();
                name.push('`');
                continue;
            }
            return (!name.is_empty()).then_some(name);
        }
        name.push(c);
    }
    None
}

pub(super) fn dump_database_of(engine: DbEngine, head: &str) -> Option<String> {
    match engine {
        DbEngine::Mysql => dump_database(head),
        DbEngine::Postgresql => postgres::dump_database(head),
    }
}

pub(super) fn read_head(path: &Path) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; 16 * 1024];
    let n = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut buf))
        .unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// Every backup in `backups\db` (both servers), newest first.
pub fn list_backups(state: &AppState) -> Vec<DbBackupFile> {
    let dir = backups_dir(state);
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<DbBackupFile> = rd
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let (engine, name_db, date, time, kind) = parse_backup_name(&file)?;
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            let path = e.path();
            Some(DbBackupFile {
                database: dump_database_of(engine, &read_head(&path)).unwrap_or(name_db),
                engine,
                taken: format!("{date} {}:{}:{}", &time[..2], &time[2..4], &time[4..]),
                kind: kind.as_str().into(),
                bytes: meta.len(),
                path: win_path(&path),
                file,
            })
        })
        .collect();
    out.sort_by(|a, b| b.taken.cmp(&a.taken).then_with(|| b.file.cmp(&a.file)));
    out
}

/// A file in `backups\db`, by name only (no folders, no other files).
pub(super) fn backup_file(state: &AppState, file: &str) -> CmdResult<PathBuf> {
    if file.contains(['/', '\\', ':']) || file.starts_with('.') || parse_backup_name(file).is_none()
    {
        return Err(CmdError::invalid(format!(
            "{file} is not a Pilotlight database backup"
        )));
    }
    let path = backups_dir(state).join(file);
    if !path.is_file() {
        return Err(CmdError::not_found(format!("no backup named {file}")));
    }
    Ok(path)
}

pub fn delete_backup(state: &AppState, file: &str) -> CmdResult<()> {
    let path = backup_file(state, file)?;
    std::fs::remove_file(&path)?;
    Ok(())
}

/// A dump of one database into `backups\db`: mysqldump (schema, data, routines, events,
/// triggers) or pg_dump. Either recreates the database itself when restored.
pub fn backup(state: &AppState, engine: DbEngine, name: &str) -> CmdResult<DbBackup> {
    let conn = connect(state, engine)?;
    if !conn.existing()?.iter().any(|d| d == name) {
        return Err(CmdError::not_found(format!("no database named {name}")));
    }
    backup_with(
        state,
        &conn,
        name,
        BackupKind::Manual,
        &AtomicBool::new(false),
        DUMP_TIMEOUT,
    )
}

pub(super) fn backup_with(
    state: &AppState,
    conn: &Server,
    name: &str,
    kind: BackupKind,
    cancel: &AtomicBool,
    timeout: Duration,
) -> CmdResult<DbBackup> {
    let engine = conn.engine();
    let dir = backups_dir(state);
    std::fs::create_dir_all(&dir)?;
    let (date, time) = crate::actions::run::local_now();
    let mut path = dir.join(backup_name(engine, name, &date, &time, kind));
    let mut n = 2;
    while path.exists() {
        path = dir.join(backup_name(
            engine,
            name,
            &date,
            &format!("{time}-{n}"),
            kind,
        ));
        n += 1;
    }
    let part = path.with_extension("sql.part");
    let mut c = conn.dump_cmd(name, &part)?;
    let tool = conn.dump_tool();
    let mut err = String::new();
    let result = crate::util::stream::run(&mut c, timeout, cancel, &mut |l| {
        err.push_str(&l);
        err.push('\n');
    });
    match result {
        Ok(o) if o.success() && part.is_file() => {
            std::fs::rename(&part, &path)?;
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            Ok(DbBackup {
                path: win_path(&path),
                bytes,
            })
        }
        other => {
            let _ = std::fs::remove_file(&part);
            Err(CmdError::Io(match other {
                Err(e) => format!("cannot start {tool}: {e}"),
                Ok(o) if o.cancelled => "the backup was stopped".into(),
                Ok(o) if o.timed_out => {
                    format!("{tool} did not finish within {} s", timeout.as_secs())
                }
                Ok(_) => format!("{tool} failed: {}", conn.client_error(&err)),
            }))
        }
    }
}

/// Puts a database back as a backup has it, on the server the file came from. The current
/// database is dumped first (unless `backup_first` is off), then dropped, so tables made since
/// the backup do not linger, and the dump is fed to the client; it creates the database itself.
pub fn restore(state: &AppState, file: &str, backup_first: bool) -> CmdResult<RestoreResult> {
    let path = backup_file(state, file)?;
    let (engine, ..) = parse_backup_name(file)
        .ok_or_else(|| CmdError::invalid(format!("{file} is not a Pilotlight database backup")))?;
    let database = dump_database_of(engine, &read_head(&path)).ok_or_else(|| {
        CmdError::invalid(format!(
            "{file} does not create a database (not a one-database dump)"
        ))
    })?;
    if is_system(engine, &database) {
        return Err(CmdError::invalid(format!(
            "{database} is a system database; Pilotlight does not restore it"
        )));
    }
    let conn = connect(state, engine)?;
    let exists = conn.existing()?.iter().any(|d| d == &database);
    let backup = if exists && backup_first {
        Some(backup_with(
            state,
            &conn,
            &database,
            BackupKind::BeforeRestore,
            &AtomicBool::new(false),
            DUMP_TIMEOUT,
        )?)
    } else {
        None
    };
    if exists {
        conn.drop(&database)?;
    }
    let kept = backup
        .as_ref()
        .map(|b| format!(" The database as it was is in {}.", b.path))
        .unwrap_or_default();
    match conn.load(&path) {
        Ok(()) => Ok(RestoreResult { database, backup }),
        Err(e) => Err(CmdError::Io(format!(
            "the restore stopped part way: {e}.{kept}"
        ))),
    }
}
