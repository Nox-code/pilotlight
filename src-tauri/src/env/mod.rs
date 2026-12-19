//! User PATH editing: `apply_user_path_edit(backups_dir, f)`. HKCU only.
pub mod fresh;
pub mod path_edit;
pub mod registry;

use std::path::{Path, PathBuf};

use crate::error::CmdError;
use crate::util::fs::now_ms;
use registry::RegKind;

/// What an edit did. `backup` is the timestamped copy of the previous value (None if unchanged).
#[derive(Debug, Clone)]
pub struct PathEditOutcome {
    pub before: String,
    pub after: String,
    pub changed: bool,
    pub backup: Option<PathBuf>,
}

/// Writes `path-original.txt` once and `path-<ms>.txt` always; returns the latter.
fn backup_value(backups_dir: &Path, value: &str) -> Result<PathBuf, CmdError> {
    std::fs::create_dir_all(backups_dir)?;
    let original = backups_dir.join("path-original.txt");
    if !original.exists() {
        std::fs::write(&original, value)?;
    }
    let stamped = backups_dir.join(format!("path-{}.txt", now_ms()));
    std::fs::write(&stamped, value)?;
    Ok(stamped)
}

/// The testable core: read -> apply -> (if changed) backup, write, broadcast.
pub fn apply_with<R, W, B, F>(
    backups_dir: &Path,
    read: R,
    write: W,
    broadcast: B,
    f: F,
) -> Result<PathEditOutcome, CmdError>
where
    R: FnOnce() -> Result<(String, RegKind), CmdError>,
    W: FnOnce(&str, RegKind) -> Result<(), CmdError>,
    B: FnOnce(),
    F: FnOnce(&str) -> String,
{
    let (before, kind) = read()?;
    let after = f(&before);
    if after == before {
        return Ok(PathEditOutcome {
            before,
            after,
            changed: false,
            backup: None,
        });
    }
    let backup = backup_value(backups_dir, &before)?;
    write(&after, kind)?;
    broadcast();
    Ok(PathEditOutcome {
        before,
        after,
        changed: true,
        backup: Some(backup),
    })
}

/// Reads the real HKCU Path, applies `f`, and writes it back (type preserved) if it changed.
pub fn apply_user_path_edit<F: FnOnce(&str) -> String>(
    backups_dir: &Path,
    f: F,
) -> Result<PathEditOutcome, CmdError> {
    if let Some(file) = crate::util::sandbox::fake_user_path_file() {
        return apply_with(
            backups_dir,
            || {
                Ok((
                    std::fs::read_to_string(&file).unwrap_or_default(),
                    registry::RegKind::ExpandSz,
                ))
            },
            |v, _| std::fs::write(&file, v).map_err(CmdError::from),
            || {},
            f,
        );
    }
    apply_with(
        backups_dir,
        registry::read_user_path,
        registry::write_user_path,
        registry::broadcast_environment_change,
        f,
    )
}

/// Read-only: the current user PATH value.
pub fn read_user_path_value() -> Result<String, CmdError> {
    if let Some(file) = crate::util::sandbox::fake_user_path_file() {
        return Ok(std::fs::read_to_string(file).unwrap_or_default());
    }
    registry::read_user_path().map(|(v, _)| v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[test]
    fn unchanged_value_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let wrote = Cell::new(false);
        let bc = Cell::new(false);
        let o = apply_with(
            dir.path(),
            || Ok(("a;b".into(), RegKind::ExpandSz)),
            |_, _| {
                wrote.set(true);
                Ok(())
            },
            || bc.set(true),
            |p| p.to_string(),
        )
        .unwrap();
        assert!(!o.changed && !wrote.get() && !bc.get());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn change_backs_up_original_once_and_keeps_kind() {
        let dir = tempfile::tempdir().unwrap();
        let backups = dir.path().join("backups");
        let written = RefCell::new(None);
        let bc = Cell::new(false);
        let o = apply_with(
            &backups,
            || Ok(("a;b".into(), RegKind::ExpandSz)),
            |v, k| {
                *written.borrow_mut() = Some((v.to_string(), k));
                Ok(())
            },
            || bc.set(true),
            |p| format!("{p};c"),
        )
        .unwrap();
        assert!(o.changed && bc.get());
        assert_eq!(
            written.borrow().clone(),
            Some(("a;b;c".to_string(), RegKind::ExpandSz))
        );
        assert_eq!(
            std::fs::read_to_string(backups.join("path-original.txt")).unwrap(),
            "a;b"
        );
        assert_eq!(std::fs::read_to_string(o.backup.unwrap()).unwrap(), "a;b");

        // second edit: path-original.txt is NOT overwritten
        apply_with(
            &backups,
            || Ok(("a;b;c".into(), RegKind::Sz)),
            |_, _| Ok(()),
            || {},
            |p| format!("{p};d"),
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(backups.join("path-original.txt")).unwrap(),
            "a;b"
        );
    }

    #[test]
    fn write_failure_skips_broadcast() {
        let dir = tempfile::tempdir().unwrap();
        let bc = Cell::new(false);
        let r = apply_with(
            dir.path(),
            || Ok(("a".into(), RegKind::Sz)),
            |_, _| Err(CmdError::win32("denied")),
            || bc.set(true),
            |_| "b".into(),
        );
        assert!(r.is_err() && !bc.get());
    }
}
