//! Finds installed PHP builds under `{root}\bin\php`.

use std::path::{Path, PathBuf};

use crate::types::PhpVersion;

/// `{root}\bin\php`.
pub fn php_root(root: &Path) -> PathBuf {
    root.join("bin").join("php")
}

/// Version number out of a folder name: `php-8.4.8-nts-Win32-vs17-x64` -> `8.4.8`.
/// Falls back to the folder name when no number is found.
pub fn parse_version(folder: &str) -> String {
    let lower = folder.to_ascii_lowercase();
    let start = lower
        .strip_prefix("php-")
        .map(|_| 4)
        .or_else(|| lower.find(|c: char| c.is_ascii_digit()));
    let Some(start) = start else {
        return folder.to_string();
    };
    let rest = &folder[start..];
    let end = rest
        .char_indices()
        .find(|&(_, c)| !(c.is_ascii_digit() || c == '.'))
        .map(|(i, _)| i)
        .unwrap_or(rest.len());
    let v = rest[..end].trim_matches('.');
    if v.is_empty() {
        folder.to_string()
    } else {
        v.to_string()
    }
}

/// Numeric sort key of a version string (`8.4.10` -> [8, 4, 10]).
pub fn version_key(version: &str) -> Vec<u64> {
    version
        .split('.')
        .map(|p| p.parse::<u64>().unwrap_or(0))
        .collect()
}

/// Every subfolder of `{root}\bin\php` that contains `php.exe`, newest first (numeric version,
/// then folder name descending). `has_cgi` reports whether `php-cgi.exe` is present too.
pub fn discover(root: &Path) -> Vec<PhpVersion> {
    let dir = php_root(root);
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<PhpVersion> = rd
        .flatten()
        .filter(|e| e.path().join("php.exe").is_file())
        .map(|e| {
            let path = e.path();
            let folder = e.file_name().to_string_lossy().into_owned();
            PhpVersion {
                version: parse_version(&folder),
                has_cgi: path.join("php-cgi.exe").is_file(),
                has_ini: path.join("php.ini").is_file(),
                path: path.to_string_lossy().into_owned(),
                folder,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        version_key(&b.version)
            .cmp(&version_key(&a.version))
            .then_with(|| b.folder.cmp(&a.folder))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions() {
        assert_eq!(parse_version("php-8.4.8-nts-Win32-vs17-x64"), "8.4.8");
        assert_eq!(parse_version("php-8.3.6-nts-Win32-vs16-x64"), "8.3.6");
        assert_eq!(parse_version("PHP-7.4.33-Win32"), "7.4.33");
        assert_eq!(parse_version("custom"), "custom");
        assert_eq!(parse_version("php-"), "php-");
    }

    #[test]
    fn discovers_newest_first_and_flags_cgi() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("bin").join("php");
        for (name, cgi) in [
            ("php-8.3.6-nts-Win32-vs16-x64", true),
            ("php-8.4.8-nts-Win32-vs17-x64", true),
            ("php-8.4.10-nts-Win32-vs17-x64", false),
        ] {
            let d = base.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("php.exe"), b"").unwrap();
            if cgi {
                std::fs::write(d.join("php-cgi.exe"), b"").unwrap();
            }
        }
        std::fs::create_dir_all(base.join("no-php-here")).unwrap();
        std::fs::write(base.join("stray.txt"), b"").unwrap();

        let v = discover(dir.path());
        let folders: Vec<_> = v.iter().map(|p| p.folder.as_str()).collect();
        assert_eq!(
            folders,
            [
                "php-8.4.10-nts-Win32-vs17-x64",
                "php-8.4.8-nts-Win32-vs17-x64",
                "php-8.3.6-nts-Win32-vs16-x64"
            ]
        );
        assert_eq!(v[0].version, "8.4.10");
        assert!(!v[0].has_cgi && v[1].has_cgi && v[2].has_cgi);
        assert!(v[1].path.ends_with("php-8.4.8-nts-Win32-vs17-x64"));
    }

    #[test]
    fn missing_dir_is_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(discover(dir.path()).is_empty());
    }
}
