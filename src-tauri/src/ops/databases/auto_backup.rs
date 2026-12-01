//! Automatic backups: one per changed database, oldest pruned past the limit.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::ops::postgres::{self};
use crate::state::AppState;
use crate::types::{DbBackup, DbBackupFile, DbEngine, DbServerState};

use super::*;

/// What one automatic backup run did.
#[derive(Debug, Default)]
pub struct AutoReport {
    /// Lines for the schedule's log.
    pub lines: Vec<String>,
    /// The first failure, when any database failed.
    pub error: Option<String>,
    pub cancelled: bool,
}

/// The automatic backups of `db` on `engine`, newest first.
pub(super) fn autos_of(list: &[DbBackupFile], engine: DbEngine, db: &str) -> Vec<DbBackupFile> {
    list.iter()
        .filter(|b| b.kind == BackupKind::Auto.as_str() && b.engine == engine && b.database == db)
        .cloned()
        .collect()
}

/// The automatic files beyond the newest `keep` (pure).
pub fn to_prune(autos_newest_first: &[DbBackupFile], keep: u32) -> &[DbBackupFile] {
    autos_newest_first
        .get(keep.max(1) as usize..)
        .unwrap_or(&[])
}

/// Whether a new dump holds the same data as the last automatic one.
pub(super) fn unchanged(last: &DbBackupFile, new: &DbBackup) -> bool {
    if last.bytes != new.bytes {
        return false;
    }
    match (std::fs::read(&last.path), std::fs::read(&new.path)) {
        (Ok(a), Ok(b)) if a == b => true,
        (Ok(a), Ok(b)) => {
            postgres::same_dump(&String::from_utf8_lossy(&a), &String::from_utf8_lossy(&b))
        }
        _ => false,
    }
}

/// Dumps every user database on each server the stack has, keeps a new file only when the
/// database changed since its last automatic backup, and deletes automatic backups beyond the
/// newest `keep`. A stopped server is not a failure: nothing can have changed.
pub fn auto_backup(state: &AppState, cancel: &AtomicBool, deadline: Instant) -> AutoReport {
    let mut r = AutoReport::default();
    let all = engines(state);
    let several = all.len() > 1;
    for engine in all {
        if r.cancelled {
            break;
        }
        let label = engine_label(engine);
        let tag = |db: &str| {
            if several {
                format!("{label} {db}")
            } else {
                db.to_string()
            }
        };
        let (server, conn) = probe_engine(state, engine);
        let Some(conn) = conn else {
            match server.state {
                DbServerState::Stopped => r.lines.push(format!(
                    "{label} is stopped, so nothing changed; nothing to back up."
                )),
                DbServerState::NoServer if engine == DbEngine::Mysql => {
                    r.lines.push("No MySQL is installed.".into())
                }
                _ => {
                    r.lines.push(format!("{label}: {}", server.detail));
                    r.error.get_or_insert(format!("{label}: {}", server.detail));
                }
            }
            continue;
        };
        let dbs: Vec<String> = match conn.existing() {
            Ok(d) => d.into_iter().filter(|n| !is_system(engine, n)).collect(),
            Err(e) => {
                r.error.get_or_insert(format!("{label}: {e}"));
                continue;
            }
        };
        if dbs.is_empty() {
            r.lines.push(format!("{label}: no user databases."));
            continue;
        }
        let keep = state.cfg().prefs.db_backup_keep.max(1);
        for db in dbs {
            if cancel.load(Ordering::SeqCst) {
                r.cancelled = true;
                break;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                r.error.get_or_insert_with(|| {
                    "ran out of time before every database was backed up".into()
                });
                r.cancelled = true;
                break;
            }
            let name = tag(&db);
            let before = autos_of(&list_backups(state), engine, &db);
            match backup_with(state, &conn, &db, BackupKind::Auto, cancel, left) {
                Err(e) => {
                    r.lines.push(format!("{name}: {e}"));
                    if cancel.load(Ordering::SeqCst) {
                        r.cancelled = true;
                        break;
                    }
                    r.error.get_or_insert_with(|| format!("{name}: {e}"));
                }
                Ok(b) => {
                    if before.first().is_some_and(|last| unchanged(last, &b)) {
                        let _ = std::fs::remove_file(&b.path);
                        r.lines
                            .push(format!("{name}: unchanged since {}", before[0].taken));
                        continue;
                    }
                    r.lines
                        .push(format!("{name}: {} ({} bytes)", b.path, b.bytes));
                    let now = autos_of(&list_backups(state), engine, &db);
                    for old in to_prune(&now, keep) {
                        match std::fs::remove_file(&old.path) {
                            Ok(()) => r
                                .lines
                                .push(format!("{name}: removed the old backup {}", old.file)),
                            Err(e) => r
                                .lines
                                .push(format!("{name}: cannot remove {}: {e}", old.file)),
                        }
                    }
                }
            }
        }
    }
    r
}
