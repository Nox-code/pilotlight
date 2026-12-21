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

/// Copies `src` to `<backups_dir>/<file name>.<unix ms>.bak` and returns the new path.
pub fn backup_file(src: &Path, backups_dir: &Path) -> io::Result<PathBuf> {
    std::fs::create_dir_all(backups_dir)?;
    let name = src
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?
        .to_string_lossy();
    let dest = backups_dir.join(format!("{name}.{}.bak", now_ms()));
    std::fs::copy(src, &dest)?;
    Ok(dest)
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

#[cfg(test)]
mod tests {
    use super::*;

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
