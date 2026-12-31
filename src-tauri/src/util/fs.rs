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

/// Copies `src` to `<backups_dir>/<file name>.<unix ms>.bak` and returns the new path.
pub fn backup_file(src: &Path, backups_dir: &Path) -> io::Result<PathBuf> {
    backup_file_why(src, backups_dir, None)
}

/// [`backup_file`], also recording `reason` (why the copy was taken) in the index.
pub fn backup_file_why(
    src: &Path,
    backups_dir: &Path,
    reason: Option<&str>,
) -> io::Result<PathBuf> {
    std::fs::create_dir_all(backups_dir)?;
    let name = src
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_string_lossy();
    let ms = now_ms();
    let file = format!("{name}.{ms}.bak");
    let dest = backups_dir.join(&file);
    std::fs::copy(src, &dest)?;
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

/// Appends one line with a single write, so two backups taken at once cannot interleave.
pub fn append_index_line(backups_dir: &Path, line: &str) -> io::Result<()> {
    use std::fs::OpenOptions;
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(backups_dir.join(BACKUP_INDEX))?;
    f.write_all(format!("{line}\n").as_bytes())
}

/// The index lines (pure): `(backup file name, original path, ms, reason)`, oldest first. Lines
/// that do not parse are skipped. Only the tests read the index so far.
#[cfg(test)]
fn parse_index(text: &str) -> Vec<(String, String, u64, Option<String>)> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| {
            Some((
                v.get("backup")?.as_str()?.to_string(),
                v.get("original")?.as_str()?.to_string(),
                v.get("ms")?.as_u64()?,
                v.get("reason").and_then(|r| r.as_str()).map(str::to_string),
            ))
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
        let b = backup_file(&src, &dir.path().join("backups")).unwrap();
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
        let dest = backup_file_why(&src, &backups, Some("php extension curl on")).unwrap();
        let text = std::fs::read_to_string(backups.join(BACKUP_INDEX)).unwrap();
        let entries = parse_index(&text);
        assert_eq!(entries.len(), 1);
        let (file, original, ms, reason) = &entries[0];
        assert_eq!(dest.file_name().unwrap().to_string_lossy(), *file);
        assert_eq!(original, &src.to_string_lossy());
        assert!(file.ends_with(&format!(".{ms}.bak")));
        assert_eq!(reason.as_deref(), Some("php extension curl on"));
        // the plain helper records no reason
        backup_file(&src, &backups).unwrap();
        assert_eq!(
            parse_index(&std::fs::read_to_string(backups.join(BACKUP_INDEX)).unwrap())[1].3,
            None
        );
    }

    #[test]
    fn a_failing_index_does_not_fail_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("my.ini");
        std::fs::write(&src, "x").unwrap();
        let backups = dir.path().join("backups");
        std::fs::create_dir_all(backups.join(BACKUP_INDEX)).unwrap(); // a folder where the index goes
        let dest = backup_file(&src, &backups).expect("the copy still succeeds");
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
            vec![("a.1.bak".to_string(), "C:/a".to_string(), 1, None)]
        );
    }
}
