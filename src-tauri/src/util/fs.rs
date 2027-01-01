//! Backup and atomic-write helpers. Every config rewrite goes through these.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Name of the index beside the backups: one JSON line per backup, saying where it came from.
pub const BACKUP_INDEX: &str = "index.jsonl";

/// Copies `src` to `<backups_dir>/<file name>.<unix ms>.bak` and returns the new path. The index
/// records where it came from and `reason`, which finishes the sentence "Before ...".
pub fn backup_file(src: &Path, backups_dir: &Path, reason: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(backups_dir)?;
    let name = src
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_string_lossy();
    let (file, dest, ms) = reserve(backups_dir, &name, now_ms())?;
    if let Err(e) = std::fs::copy(src, &dest) {
        let _ = std::fs::remove_file(&dest);
        return Err(e);
    }
    // the copy is the backup; a missing index line only loses where it came from
    let line = serde_json::json!({
        "backup": file,
        "original": src.to_string_lossy(),
        "ms": ms,
        "kind": "file",
        "reason": reason,
    });
    if let Err(e) = append_index_line(backups_dir, &line.to_string()) {
        log::warn!("cannot record backup {file} in the index: {e}");
    }
    Ok(dest)
}

/// Creates an empty `<name>.<ms>.bak` nobody else has: two files of the same name (each PHP
/// version's php.ini) can be backed up in the same millisecond, and the second would replace the
/// first. Returns the file name, its path and the time used.
fn reserve(backups_dir: &Path, name: &str, mut ms: u64) -> io::Result<(String, PathBuf, u64)> {
    loop {
        let file = format!("{name}.{ms}.bak");
        let dest = backups_dir.join(&file);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest)
        {
            Ok(_) => return Ok((file, dest, ms)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => ms += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Appends one line with a single write, so two backups taken at once cannot interleave.
pub fn append_index_line(backups_dir: &Path, line: &str) -> io::Result<()> {
    use std::fs::OpenOptions;
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(backups_dir.join(BACKUP_INDEX))?;
    f.write_all(format!("{line}\n").as_bytes())
}

/// One line of the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupRecord {
    /// The copy's file name in the backups folder.
    pub file: String,
    pub original: String,
    pub ms: u64,
    /// Missing in lines written before 0.50.0.
    pub reason: Option<String>,
}

/// The index lines (pure), oldest first. Lines that do not parse are skipped.
pub fn parse_index(text: &str) -> Vec<BackupRecord> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| {
            Some(BackupRecord {
                file: v.get("backup")?.as_str()?.to_string(),
                original: v.get("original")?.as_str()?.to_string(),
                ms: v.get("ms")?.as_u64()?,
                reason: v.get("reason").and_then(|r| r.as_str()).map(str::to_string),
            })
        })
        .collect()
}

/// Writes to a sibling temp file, then renames over `path` (replacing it).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_string_lossy();
    // unique per call, so two writers of the same file never share (and corrupt) one temp file
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_file_name(format!(
        ".{name}.{}-{seq}.pilotlight-tmp",
        std::process::id()
    ));
    let write_synced = || -> io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all() // flush to disk before the rename makes it visible
    };
    if let Err(e) = write_synced().and_then(|_| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// `<path>.1`: where a log goes when it rolls over.
pub fn rotated_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".1");
    PathBuf::from(s)
}

/// Renames `path` to `<path>.1` (replacing an older one) when it is larger than `max`. Fails when
/// another program holds either file open without delete sharing; the caller should then carry
/// on appending and say so, since the next call tries again.
pub fn rotate_if_large(path: &Path, max: u64) -> io::Result<bool> {
    match std::fs::metadata(path) {
        Ok(m) if m.len() > max => {
            std::fs::rename(path, rotated_path(path))?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotate_if_large_moves_a_big_file_and_replaces_the_old_copy() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.log");
        assert!(
            !rotate_if_large(&p, 10).unwrap(),
            "a missing file is left alone"
        );
        std::fs::write(&p, "0123456789").unwrap();
        assert!(!rotate_if_large(&p, 100).unwrap());
        std::fs::write(rotated_path(&p), "older").unwrap();
        assert!(rotate_if_large(&p, 5).unwrap());
        assert!(!p.exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("a.log.1")).unwrap(),
            "0123456789"
        );
    }

    #[test]
    fn rotate_if_large_fails_while_another_program_locks_the_old_copy() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.log");
        std::fs::write(&p, "0123456789").unwrap();
        std::fs::write(rotated_path(&p), "older").unwrap();
        // FILE_SHARE_READ only, as some log viewers open files
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(rotated_path(&p))
            .unwrap();
        assert!(rotate_if_large(&p, 5).is_err());
        assert!(
            p.exists(),
            "the log stays where it was, so appending goes on"
        );
    }

    #[test]
    fn backup_copies_bytes_with_bak_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("laragon.ini");
        std::fs::write(&src, b"a=1\r\n").unwrap();
        let b = backup_file(&src, &dir.path().join("backups"), "a test").unwrap();
        assert!(b
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("laragon.ini."));
        assert!(b.extension().unwrap() == "bak");
        assert_eq!(std::fs::read(&b).unwrap(), b"a=1\r\n");
    }

    #[test]
    fn write_atomic_replaces_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("f.conf");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two\r\n").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two\r\n");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}

#[cfg(test)]
mod backup_index_tests {
    use super::*;

    #[test]
    fn a_backup_is_listed_with_its_origin_and_reason() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("php.ini");
        std::fs::write(&src, "a=1").unwrap();
        let backups = dir.path().join("backups");
        let dest = backup_file(&src, &backups, "turning curl on").unwrap();
        let text = std::fs::read_to_string(backups.join(BACKUP_INDEX)).unwrap();
        let entries = parse_index(&text);
        assert_eq!(entries.len(), 1);
        let e = &entries[0];
        assert_eq!(dest.file_name().unwrap().to_string_lossy(), e.file);
        assert_eq!(e.original, src.to_string_lossy());
        assert!(e.file.ends_with(&format!(".{}.bak", e.ms)));
        assert_eq!(e.reason.as_deref(), Some("turning curl on"));
    }

    #[test]
    fn same_name_and_millisecond_keep_both_copies() {
        let dir = tempfile::tempdir().unwrap();
        let (a, a_path, a_ms) = reserve(dir.path(), "php.ini", 5).unwrap();
        std::fs::write(&a_path, "8.3").unwrap();
        let (b, _, b_ms) = reserve(dir.path(), "php.ini", 5).unwrap();
        assert_eq!((a.as_str(), a_ms), ("php.ini.5.bak", 5));
        assert_eq!((b.as_str(), b_ms), ("php.ini.6.bak", 6));
        assert_eq!(std::fs::read(&a_path).unwrap(), b"8.3");
    }

    #[test]
    fn a_missing_source_leaves_no_empty_copy() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        assert!(backup_file(&dir.path().join("gone.ini"), &backups, "a test").is_err());
        assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 0);
    }

    #[test]
    fn a_failing_index_does_not_fail_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("my.ini");
        std::fs::write(&src, "x").unwrap();
        let backups = dir.path().join("backups");
        std::fs::create_dir_all(backups.join(BACKUP_INDEX)).unwrap(); // a folder where the index goes
        let dest = backup_file(&src, &backups, "a test").expect("the copy still succeeds");
        assert_eq!(std::fs::read(&dest).unwrap(), b"x");
    }

    #[test]
    fn parallel_backups_write_whole_lines() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        std::fs::create_dir_all(&backups).unwrap();
        let mut handles = Vec::new();
        for i in 0..8 {
            let b = backups.clone();
            handles.push(std::thread::spawn(move || {
                for j in 0..25 {
                    append_index_line(&b, &format!("{{\"n\":{i},\"j\":{j}}}")).unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let text = std::fs::read_to_string(backups.join(BACKUP_INDEX)).unwrap();
        assert_eq!(text.lines().count(), 200);
        assert!(text
            .lines()
            .all(|l| serde_json::from_str::<serde_json::Value>(l).is_ok()));
    }

    #[test]
    fn unparseable_lines_are_skipped() {
        let text =
            "not json\n{\"backup\":\"a.1.bak\",\"original\":\"C:/a\",\"ms\":1}\n{\"backup\":5}\n";
        let entries = parse_index(text);
        assert_eq!(
            entries,
            vec![BackupRecord {
                file: "a.1.bak".into(),
                original: "C:/a".into(),
                ms: 1,
                reason: None,
            }]
        );
    }
}
