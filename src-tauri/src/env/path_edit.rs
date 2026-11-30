//! Pure edits of a `;`-separated PATH string. Every entry not removed or inserted is kept
//! byte-identical (spelling, case, slashes, `%VAR%`, empty entries).

use std::path::PathBuf;

use crate::util::paths::is_under_or_same;

/// Result of an edit: the new PATH value and the entries that were removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathEdit {
    pub value: String,
    pub removed: Vec<String>,
}

fn under_any(entry: &str, dirs: &[&str]) -> bool {
    !entry.trim().is_empty() && dirs.iter().any(|d| is_under_or_same(entry, d))
}

/// Entries of `path` that sit under `php_root`, in order, as written.
pub fn php_entries(path: &str, php_root: &str) -> Vec<String> {
    path.split(';')
        .filter(|e| under_any(e, &[php_root]))
        .map(str::to_string)
        .collect()
}

/// Removes every entry under `php_root` and inserts `new_dir` at the first removed index (or at
/// the front if none was removed).
pub fn set_php_entry(path: &str, php_root: &str, new_dir: &str) -> PathEdit {
    if path.is_empty() {
        return PathEdit {
            value: new_dir.to_string(),
            removed: Vec::new(),
        };
    }
    let mut out: Vec<&str> = Vec::new();
    let mut removed = Vec::new();
    let mut insert_at: Option<usize> = None;
    for e in path.split(';') {
        if under_any(e, &[php_root]) {
            insert_at.get_or_insert(out.len());
            removed.push(e.to_string());
        } else {
            out.push(e);
        }
    }
    out.insert(insert_at.unwrap_or(0), new_dir);
    PathEdit {
        value: out.join(";"),
        removed,
    }
}

/// After a version switch: re-points the entries under `family` at `new_dir`, but only when
/// PATH has one (the user chose Add to PATH) and it is not already right. `None` = leave PATH alone.
pub fn follow_entry(path: &str, family: &str, new_dir: &str) -> Option<PathEdit> {
    if php_entries(path, family).is_empty() {
        return None;
    }
    let e = set_php_entry(path, family, new_dir);
    (e.value != path).then_some(e)
}

/// Removes every entry under (or equal to) any of `dirs`.
pub fn remove_under(path: &str, dirs: &[PathBuf]) -> PathEdit {
    let dirs: Vec<String> = dirs
        .iter()
        .map(|d| d.to_string_lossy().into_owned())
        .collect();
    let refs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    let mut kept: Vec<&str> = Vec::new();
    let mut removed = Vec::new();
    for e in path.split(';') {
        if under_any(e, &refs) {
            removed.push(e.to_string());
        } else {
            kept.push(e);
        }
    }
    if removed.is_empty() {
        return PathEdit {
            value: path.to_string(),
            removed,
        };
    }
    PathEdit {
        value: kept.join(";"),
        removed,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A typical Laragon user Path: Laragon's own folders, two PHP versions and an unexpanded variable.
    pub const FIXTURE: &str = concat!(
        "C:\\laragon\\bin\\php\\php-8.4.8-nts-Win32-vs17-x64;",
        "C:\\laragon\\bin;",
        "C:\\laragon\\bin\\apache\\httpd-2.4.54-win64-VS16\\bin;",
        "C:\\laragon\\bin\\composer;",
        "C:\\laragon\\bin\\git\\bin;",
        "C:\\laragon\\bin\\git\\cmd;",
        "C:\\laragon\\bin\\git\\mingw64\\bin;",
        "C:\\laragon\\bin\\git\\usr\\bin;",
        "C:\\laragon\\utils;",
        "C:\\laragon\\bin\\mysql\\mysql-8.0.40-winx64\\bin;",
        "C:\\laragon\\bin\\nginx\\nginx-1.22.0;",
        "C:\\laragon\\bin\\ngrok;",
        "C:\\laragon\\bin\\notepad++;",
        "C:\\laragon\\bin\\python\\python-3.10;",
        "C:\\laragon\\bin\\python\\python-3.10\\Scripts;",
        "C:\\laragon\\bin\\php\\php-8.3.6-nts-Win32-vs16-x64;",
        "C:\\laragon\\bin\\redis\\redis-x64-5.0.14.1;",
        "C:\\laragon\\bin\\telnet;",
        "%USERPROFILE%\\AppData\\Local\\Microsoft\\WindowsApps;",
        "C:\\laragon\\usr\\bin"
    );
    const PHP_ROOT: &str = "C:\\laragon\\bin\\php";
    const NEW84: &str = "C:\\laragon\\bin\\php\\php-8.4.8-nts-Win32-vs17-x64";
    const NEW83: &str = "C:\\laragon\\bin\\php\\php-8.3.6-nts-Win32-vs16-x64";

    fn others(p: &str) -> Vec<&str> {
        p.split(';')
            .filter(|e| !e.to_lowercase().contains("\\bin\\php\\"))
            .collect()
    }

    #[test]
    fn php_entries_lists_both_versions() {
        assert_eq!(php_entries(FIXTURE, PHP_ROOT), vec![NEW84, NEW83]);
    }

    #[test]
    fn set_php_entry_leaves_exactly_one_and_others_identical() {
        let r = set_php_entry(FIXTURE, PHP_ROOT, NEW83);
        assert_eq!(php_entries(&r.value, PHP_ROOT), vec![NEW83]);
        assert_eq!(r.removed, vec![NEW84, NEW83]);
        assert_eq!(others(&r.value), others(FIXTURE));
        // inserted where the first php entry used to be
        assert!(r.value.starts_with(NEW83));
        assert!(r
            .value
            .contains("%USERPROFILE%\\AppData\\Local\\Microsoft\\WindowsApps"));
    }

    #[test]
    fn comparison_ignores_case_and_slashes() {
        let path = "C:\\x;c:/LARAGON/Bin/PHP/php-7.4/;C:\\y";
        let r = set_php_entry(path, "C:\\laragon\\bin\\php", NEW84);
        assert_eq!(r.value, format!("C:\\x;{NEW84};C:\\y"));
        assert_eq!(r.removed, vec!["c:/LARAGON/Bin/PHP/php-7.4/"]);
    }

    #[test]
    fn set_php_entry_is_idempotent() {
        let once = set_php_entry(FIXTURE, PHP_ROOT, NEW83);
        let twice = set_php_entry(&once.value, PHP_ROOT, NEW83);
        assert_eq!(once.value, twice.value);
    }

    #[test]
    fn no_php_entry_inserts_at_front() {
        let r = set_php_entry("C:\\a;C:\\b", PHP_ROOT, NEW84);
        assert_eq!(r.value, format!("{NEW84};C:\\a;C:\\b"));
        assert!(r.removed.is_empty());
        assert_eq!(set_php_entry("", PHP_ROOT, NEW84).value, NEW84);
    }

    #[test]
    fn siblings_of_php_root_are_not_php_entries() {
        let path = "C:\\laragon\\bin\\php-tools;C:\\laragon\\bin\\php\\php-8.3.6";
        assert_eq!(
            php_entries(path, PHP_ROOT),
            vec!["C:\\laragon\\bin\\php\\php-8.3.6"]
        );
    }

    #[test]
    fn remove_under_keeps_git_composer_python_and_bin() {
        let dirs: Vec<PathBuf> = [
            "C:\\laragon\\bin\\php",
            "C:\\laragon\\bin\\apache",
            "C:\\laragon\\bin\\mysql",
            "C:\\laragon\\bin\\nginx",
            "C:\\laragon\\bin\\redis",
            "C:\\laragon\\bin\\memcached",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        let r = remove_under(FIXTURE, &dirs);
        assert_eq!(r.removed.len(), 6);
        for keep in [
            "bin\\git\\cmd",
            "bin\\composer",
            "python-3.10\\Scripts",
            "C:\\laragon\\bin;",
            "usr\\bin",
            "%USERPROFILE%",
            "utils",
        ] {
            assert!(r.value.contains(keep), "{keep} must survive");
        }
        assert!(!r.value.contains("php-8.4.8"));
        assert!(!r.value.contains("httpd-2.4.54"));
        assert!(!r.value.contains("mysql-8.0.40"));
        assert!(!r.value.contains("nginx-1.22"));
        assert!(!r.value.contains("redis-x64"));
    }

    #[test]
    fn remove_under_noop_returns_input_unchanged() {
        let r = remove_under("C:\\a;;C:\\b;", &[PathBuf::from("C:\\zzz")]);
        assert_eq!(r.value, "C:\\a;;C:\\b;");
        assert!(r.removed.is_empty());
    }

    #[test]
    fn follow_only_touches_a_path_that_has_the_tool() {
        let fam = r"C:\k\bin\mysql";
        let new = r"C:\k\bin\mysql\mariadb-12\bin";
        assert!(
            follow_entry(r"C:\a;C:\b", fam, new).is_none(),
            "not added to PATH: left alone"
        );
        let r = follow_entry(r"C:\a;C:\k\bin\mysql\mysql-8\bin;C:\b", fam, new).unwrap();
        assert_eq!(r.value, format!(r"C:\a;{new};C:\b"));
        assert!(
            follow_entry(&r.value, fam, new).is_none(),
            "already right: nothing to do"
        );
    }
}
