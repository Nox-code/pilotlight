//! Laragon adapter: read `usr/laragon.ini` to seed `pilotlight.json` versions once, and mirror version
//! changes back (backup first, byte-preserving `ini::set`). Only used in `laragon` mode.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use crate::config::PilotlightJson;
use crate::util::{fs, ini};

pub fn ini_path(root: &Path) -> PathBuf {
    root.join("usr").join("laragon.ini")
}

/// Reads laragon.ini; `None` if it does not exist or cannot be read as UTF-8 text.
pub fn read_ini(root: &Path) -> Option<String> {
    std::fs::read_to_string(ini_path(root)).ok()
}

/// `[section] Version` from the ini text (empty values count as absent).
pub fn ini_version(content: &str, section: &str) -> Option<String> {
    ini::get(content, section, "Version").filter(|v| !v.is_empty())
}

/// Pure seeding: for each `(key, section)` without an entry in `versions`, copies
/// `[section] Version` from the ini. Returns true if anything was added.
pub fn seed_from_ini(
    content: &str,
    versions: &mut BTreeMap<String, String>,
    pairs: &[(String, String)],
) -> bool {
    let mut changed = false;
    for (key, section) in pairs {
        if versions.contains_key(key) {
            continue;
        }
        if let Some(v) = ini_version(content, section) {
            versions.insert(key.clone(), v);
            changed = true;
        }
    }
    changed
}

/// IO wrapper: seeds `cfg.versions` from `{root}\usr\laragon.ini`. Returns true if `cfg`
/// changed (the caller then saves it). No-op when the ini is missing.
pub fn seed_versions(root: &Path, cfg: &mut PilotlightJson, pairs: &[(String, String)]) -> bool {
    match read_ini(root) {
        Some(content) => seed_from_ini(&content, &mut cfg.versions, pairs),
        None => false,
    }
}

/// Writes `[section] Version=<folder>` into `{root}\usr\laragon.ini`: backup into `backups`
/// first, then an atomic byte-preserving rewrite. Returns the backup path, or `None` when
/// the value was already current (nothing written).
pub fn mirror_version(
    root: &Path,
    section: &str,
    folder: &str,
    backups: &Path,
) -> io::Result<Option<PathBuf>> {
    let path = ini_path(root);
    let content = std::fs::read_to_string(&path)?;
    if ini::get(&content, section, "Version").as_deref() == Some(folder) {
        return Ok(None);
    }
    let backup = fs::backup_file(&path, backups, &format!("setting {section} to {folder}"))?;
    let updated = ini::set(&content, section, "Version", folder);
    fs::write_atomic(&path, updated.as_bytes())?;
    Ok(Some(backup))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::ini::testdata::LARAGON_INI;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn seeds_only_missing_keys() {
        let mut v = BTreeMap::new();
        v.insert("mysql".to_string(), "mine".to_string());
        let changed = seed_from_ini(
            LARAGON_INI,
            &mut v,
            &pairs(&[
                ("php", "php"),
                ("mysql", "mysql"),
                ("apache", "apache"),
                ("mailpit", "mailpit"),
                ("postgres", "postgresql"),
            ]),
        );
        assert!(changed);
        assert_eq!(v["php"], "php-8.4.8-nts-Win32-vs17-x64");
        assert_eq!(v["mysql"], "mine");
        assert_eq!(v["apache"], "httpd-2.4.54-win64-VS16");
        assert!(!v.contains_key("mailpit"));
        assert!(!v.contains_key("postgres")); // section without Version
        assert!(!seed_from_ini(
            LARAGON_INI,
            &mut v,
            &pairs(&[("php", "php")])
        ));
    }

    #[test]
    fn seed_versions_reads_the_ini_from_root() {
        let root = tempfile::tempdir().unwrap();
        let mut cfg = PilotlightJson::default();
        assert!(!seed_versions(
            root.path(),
            &mut cfg,
            &pairs(&[("php", "php")])
        )); // standalone: no ini
        std::fs::create_dir_all(root.path().join("usr")).unwrap();
        std::fs::write(ini_path(root.path()), LARAGON_INI).unwrap();
        assert!(seed_versions(
            root.path(),
            &mut cfg,
            &pairs(&[("php", "php")])
        ));
        assert_eq!(cfg.versions["php"], "php-8.4.8-nts-Win32-vs17-x64");
    }

    #[test]
    fn mirror_backs_up_and_changes_only_the_version_line() {
        let root = tempfile::tempdir().unwrap();
        let backups = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("usr")).unwrap();
        std::fs::write(ini_path(root.path()), LARAGON_INI).unwrap();

        let backup = mirror_version(
            root.path(),
            "php",
            "php-8.3.6-nts-Win32-vs16-x64",
            backups.path(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(std::fs::read_to_string(backup).unwrap(), LARAGON_INI);
        let now = std::fs::read_to_string(ini_path(root.path())).unwrap();
        assert_eq!(
            now,
            LARAGON_INI.replace(
                "php-8.4.8-nts-Win32-vs17-x64",
                "php-8.3.6-nts-Win32-vs16-x64"
            )
        );

        // already current: no write, no backup
        assert!(mirror_version(
            root.path(),
            "php",
            "php-8.3.6-nts-Win32-vs16-x64",
            backups.path()
        )
        .unwrap()
        .is_none());
        // the backup, and the index beside it (which is not a backup)
        let files = std::fs::read_dir(backups.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name() != crate::util::fs::BACKUP_INDEX);
        assert_eq!(files.count(), 1);
    }

    #[test]
    fn mirror_without_ini_is_an_error() {
        let root = tempfile::tempdir().unwrap();
        assert!(mirror_version(root.path(), "php", "x", root.path()).is_err());
    }
}
