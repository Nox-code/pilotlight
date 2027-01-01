//! The History page: the copies Pilotlight keeps of every config file it changes, what each one
//! would change, and putting one back. Only backups in the index can be restored, since only it
//! says where a copy came from.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::error::{CmdError, CmdResult};
use crate::ops::{configs, win_path};
use crate::sites::hosts;
use crate::state::AppState;
use crate::types::{
    BackupDiff, BackupGroup, BackupList, BackupVersion, DiffKind, DiffRow, RestoreReport,
};
use crate::util::fs::{backup_file, parse_index, write_atomic, BackupRecord, BACKUP_INDEX};
use crate::util::linediff::{self, DiffLine};
use crate::util::paths;

/// Programs and bundles an update moved aside: nothing to read or compare.
const NOT_CONFIG: &[&str] = &["exe", "dll", "phar", "zip", "pem"];
const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// Unchanged lines shown around each change.
const CONTEXT: usize = 3;
const REASON: &str = "restoring an older version";

fn read_index(backups: &Path) -> Vec<BackupRecord> {
    let text = std::fs::read(backups.join(BACKUP_INDEX)).unwrap_or_default();
    parse_index(&String::from_utf8_lossy(&text))
}

/// A bare file name, so an index line can never point outside the backups folder.
fn is_plain_name(file: &str) -> bool {
    !file.contains([':', '/', '\\']) && Path::new(file).file_name().is_some_and(|n| n == file)
}

fn is_config(original: &str) -> bool {
    let ext = Path::new(original)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    !ext.is_some_and(|e| NOT_CONFIG.contains(&e.as_str()))
}

/// Groups the index by original file (pure but for `size`, which is `None` for a copy that is
/// gone). Before 0.50.0 two backups could share a name; the later line is the one on disk.
fn group(records: Vec<BackupRecord>, size: &dyn Fn(&str) -> Option<u64>) -> Vec<BackupGroup> {
    let mut seen = HashSet::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<BackupGroup> = Vec::new();
    for r in records.into_iter().rev() {
        if !is_plain_name(&r.file) || !seen.insert(r.file.clone()) || !is_config(&r.original) {
            continue;
        }
        let Some(size) = size(&r.file) else { continue };
        let i = *at.entry(paths::norm(&r.original)).or_insert_with(|| {
            let path = Path::new(&r.original);
            groups.push(BackupGroup {
                path: win_path(path),
                label: path
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                exists: false,
                versions: Vec::new(),
            });
            groups.len() - 1
        });
        groups[i].versions.push(BackupVersion {
            id: r.file,
            ms: r.ms,
            size,
            reason: r.reason,
        });
    }
    for g in &mut groups {
        g.versions.sort_by_key(|v| std::cmp::Reverse(v.ms));
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.versions.first().map_or(0, |v| v.ms)));
    groups
}

pub fn list(state: &AppState) -> BackupList {
    let dir = &state.paths.backups;
    let records = read_index(dir);
    let known: HashSet<String> = records.iter().map(|r| r.file.clone()).collect();
    let unknown = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".bak") && !known.contains(n))
                .count()
        })
        .unwrap_or(0);
    let mut groups = group(records, &|f| {
        std::fs::metadata(dir.join(f)).ok().map(|m| m.len())
    });
    for g in &mut groups {
        g.exists = Path::new(&g.path).is_file();
    }
    BackupList {
        groups,
        unknown: unknown as u32,
        folder: win_path(dir),
    }
}

/// The original path and the text of backup `id`.
fn open(backups: &Path, id: &str) -> CmdResult<(PathBuf, String)> {
    let record = read_index(backups)
        .into_iter()
        .rev()
        .find(|r| r.file == id && is_plain_name(&r.file) && is_config(&r.original))
        .ok_or_else(|| CmdError::not_found(format!("no backup {id}")))?;
    let text = read_text(&backups.join(&record.file))?;
    Ok((PathBuf::from(record.original), text))
}

fn read_text(path: &Path) -> CmdResult<String> {
    let err = |e| CmdError::Io(format!("cannot read {}: {e}", path.display()));
    if std::fs::metadata(path).map_err(err)?.len() > MAX_BYTES {
        return Err(CmdError::invalid(format!(
            "{} is too big to show here",
            path.display()
        )));
    }
    String::from_utf8(std::fs::read(path).map_err(err)?)
        .map_err(|_| CmdError::invalid(format!("{} is not UTF-8 text", path.display())))
}

/// The file as it is now; `None` when it is gone.
fn current(path: &Path) -> CmdResult<Option<String>> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        _ => read_text(path).map(Some),
    }
}

/// The diff with long unchanged stretches folded into gaps (pure).
fn rows(lines: Vec<DiffLine>) -> Vec<DiffRow> {
    let changed: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| !matches!(l, DiffLine::Same(_)))
        .map(|(i, _)| i)
        .collect();
    let near = |i: usize| {
        let next = changed.partition_point(|c| *c < i);
        changed.get(next).is_some_and(|c| c - i <= CONTEXT)
            || next > 0 && i - changed[next - 1] <= CONTEXT
    };
    let mut out: Vec<DiffRow> = Vec::new();
    for (i, line) in lines.into_iter().enumerate() {
        let (kind, text) = match line {
            DiffLine::Same(t) if near(i) => (DiffKind::Same, t),
            DiffLine::Same(_) => match out.last_mut() {
                Some(r) if r.kind == DiffKind::Gap => {
                    r.count += 1;
                    continue;
                }
                _ => (DiffKind::Gap, String::new()),
            },
            DiffLine::Removed(t) => (DiffKind::Removed, t),
            DiffLine::Added(t) => (DiffKind::Added, t),
        };
        out.push(DiffRow {
            kind,
            text,
            count: 1,
        });
    }
    out
}

pub fn diff(state: &AppState, id: &str) -> CmdResult<BackupDiff> {
    let (path, backup) = open(&state.paths.backups, id)?;
    let now = current(&path)?;
    let text = now.as_deref().unwrap_or("");
    let rows = rows(linediff::diff(text, &backup));
    let count = |k: DiffKind| rows.iter().filter(|r| r.kind == k).count() as u32;
    Ok(BackupDiff {
        added: count(DiffKind::Added),
        removed: count(DiffKind::Removed),
        identical: now.as_deref() == Some(backup.as_str()),
        line_endings_differ: now.is_some() && linediff::line_endings_differ(text, &backup),
        exists: now.is_some(),
        rows,
    })
}

/// Writes `text` over `path`, backing up what is there. Returns that backup.
fn put_back(path: &Path, text: &str, backups: &Path) -> CmdResult<Option<PathBuf>> {
    if !path.parent().is_some_and(Path::is_dir) {
        return Err(CmdError::not_found(format!(
            "the folder {} was in is gone",
            path.display()
        )));
    }
    let backup = if path.exists() {
        Some(backup_file(path, backups, REASON)?)
    } else {
        None
    };
    write_atomic(path, text.as_bytes())
        .map_err(|e| CmdError::Io(format!("cannot write {}: {e}", path.display())))?;
    Ok(backup)
}

/// Puts backup `id` back. The Config page's files go through its syntax check, restart and
/// rollback; the hosts file through its elevated copy. Assumes the operation lock.
pub fn restore(state: &AppState, id: &str) -> CmdResult<RestoreReport> {
    let backups = &state.paths.backups;
    let (path, text) = open(backups, id)?;
    let mut report = RestoreReport {
        path: win_path(&path),
        changed: false,
        backup: None,
        restarted: None,
        check_output: None,
    };
    if current(&path)?.as_deref() == Some(text.as_str()) {
        return Ok(report);
    }
    report.changed = true;
    if paths::same_path(
        &path.to_string_lossy(),
        &hosts::hosts_path().to_string_lossy(),
    ) {
        hosts::write_elevated(&text, &state.paths.home, backups, REASON)?;
    } else if let Some(saved) = configs::replace(state, &path, &text, REASON) {
        let saved = saved?;
        report.backup = saved.backup;
        report.check_output = saved.check_output;
        report.restarted = saved.restarted.then_some(saved.file.service_label);
    } else {
        report.backup = put_back(&path, &text, backups)?.map(|b| win_path(&b));
        if path.starts_with(&state.paths.services) {
            state.reload();
        }
    }
    log::info!("restored {} from {id}", report.path);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(file: &str, original: &str, ms: u64) -> BackupRecord {
        BackupRecord {
            file: file.into(),
            original: original.into(),
            ms,
            reason: None,
        }
    }

    #[test]
    fn versions_are_grouped_by_file_newest_first() {
        let g = group(
            vec![
                rec("php.ini.1.bak", r"C:\php83\php.ini", 1),
                rec("php.ini.2.bak", r"C:\php84\php.ini", 2),
                rec("php.ini.3.bak", "c:/PHP83/php.ini", 3),
                rec("gone.ini.4.bak", r"C:\gone.ini", 4),
            ],
            &|f| (!f.starts_with("gone")).then_some(10),
        );
        let ids: Vec<Vec<&str>> = g
            .iter()
            .map(|g| g.versions.iter().map(|v| v.id.as_str()).collect())
            .collect();
        assert_eq!(
            ids,
            [
                vec!["php.ini.3.bak", "php.ini.1.bak"],
                vec!["php.ini.2.bak"]
            ]
        );
        assert_eq!(g[0].label, "php.ini");
    }

    #[test]
    fn a_reused_name_belongs_to_its_last_line() {
        let g = group(
            vec![
                rec("php.ini.1.bak", r"C:\php83\php.ini", 1),
                rec("php.ini.1.bak", r"C:\php84\php.ini", 1),
            ],
            &|_| Some(1),
        );
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].path, r"C:\php84\php.ini");
    }

    #[test]
    fn programs_and_names_with_a_path_are_left_out() {
        let g = group(
            vec![
                rec("mailpit.exe.1.bak", r"C:\mailpit.exe", 1),
                rec(r"..\pilotlight.json", r"C:\a.ini", 2),
                rec("C:x.bak", r"C:\a.ini", 3),
                rec("..", r"C:\a.ini", 4),
            ],
            &|_| Some(1),
        );
        assert!(g.is_empty());
    }

    #[test]
    fn far_unchanged_lines_become_gaps() {
        let old: Vec<String> = (0..20).map(|i| format!("l{i}")).collect();
        let mut new = old.clone();
        new[10] = "changed".into();
        let r = rows(linediff::diff(&old.join("\n"), &new.join("\n")));
        let kinds: Vec<(DiffKind, u32)> = r.iter().map(|r| (r.kind, r.count)).collect();
        use DiffKind::*;
        assert_eq!(
            kinds,
            [
                (Gap, 7),
                (Same, 1),
                (Same, 1),
                (Same, 1),
                (Removed, 1),
                (Added, 1),
                (Same, 1),
                (Same, 1),
                (Same, 1),
                (Gap, 6),
            ]
        );
        assert_eq!(
            rows(linediff::diff("a\nb", "a\nb")),
            [DiffRow {
                kind: Gap,
                text: String::new(),
                count: 2
            }]
        );
    }

    #[test]
    fn putting_a_version_back_keeps_the_one_it_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        let file = dir.path().join("a.ini");
        std::fs::write(&file, "old\r\n").unwrap();
        let first = backup_file(&file, &backups, "an edit").unwrap();
        std::fs::write(&file, "new\r\n").unwrap();

        let id = first.file_name().unwrap().to_string_lossy().into_owned();
        let (path, text) = open(&backups, &id).unwrap();
        let replaced = put_back(&path, &text, &backups).unwrap().unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"old\r\n");
        assert_eq!(std::fs::read(replaced).unwrap(), b"new\r\n");

        std::fs::remove_file(&file).unwrap();
        assert_eq!(put_back(&path, &text, &backups).unwrap(), None);
        assert_eq!(std::fs::read(&file).unwrap(), b"old\r\n");

        assert!(open(&backups, "index.jsonl").is_err());
        assert!(put_back(&dir.path().join("no/a.ini"), "x", &backups).is_err());
    }
}
