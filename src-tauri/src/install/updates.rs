//! Staying up to date: newer versions of what the stack already has (from the catalogs Setup
//! already parses) and a monthly refresh of the CA bundle PHP uses.
//!
//! Versioned tools (PHP, Apache, Nginx, Node, MariaDB, PostgreSQL, Redis, Memcached) are offered
//! the newest release on the same line (PHP 8.4.x, Node 22.x), installed side by side; Pilotlight never
//! switches to it on its own. Single-copy tools (Composer, Mailpit, cloudflared, Adminer) are
//! replaced in place, with a backup. HeidiSQL is left alone: its saved sessions live in its folder.

use std::path::Path;
use std::time::Duration;

use super::catalog::{self, Pkg};
use crate::php::discover::{parse_version, version_key};
use crate::types::{Tool, ToolUpdate};

/// Tools with version folders (the Setup row's `installed` list).
pub const VERSIONED: &[Tool] = &[
    Tool::Php,
    Tool::Apache,
    Tool::Nginx,
    Tool::Node,
    Tool::Mysql,
    Tool::Postgresql,
    Tool::Redis,
    Tool::Memcached,
];

/// Single-copy tools that update in place.
pub const SINGLE: &[Tool] = &[
    Tool::Composer,
    Tool::Mailpit,
    Tool::Cloudflared,
    Tool::Adminer,
];

/// How many leading parts of a version make its line: an update never crosses a line, since a
/// new PHP minor or Node major can break sites.
pub fn line_parts(tool: Tool) -> usize {
    match tool {
        Tool::Node | Tool::Postgresql | Tool::Redis => 1,
        _ => 2,
    }
}

fn line(tool: Tool, version: &str) -> Vec<u64> {
    let mut k = version_key(version);
    k.truncate(line_parts(tool));
    k
}

/// For each line among `installed` folders, the catalog's newer release on it, if the newest
/// installed one is older and the newer one is not installed yet (pure). MariaDB packages are
/// only compared with `mariadb-*` folders (MySQL shares `bin\mysql`).
pub fn newer_on_line(tool: Tool, installed: &[String], catalog: &[Pkg]) -> Vec<ToolUpdate> {
    let mut out: Vec<ToolUpdate> = Vec::new();
    for p in catalog {
        if p.version.is_empty() || installed.iter().any(|f| f.eq_ignore_ascii_case(&p.folder)) {
            continue;
        }
        let mariadb = p.tool == Tool::Mariadb;
        let want = line(tool, &p.version);
        let newest = installed
            .iter()
            .filter(|f| !mariadb || f.to_ascii_lowercase().starts_with("mariadb"))
            .map(|f| parse_version(f))
            .filter(|v| line(tool, v) == want)
            .max_by_key(|v| version_key(v));
        let Some(current) = newest else { continue };
        if version_key(&p.version) <= version_key(&current)
            || out.iter().any(|u| line(tool, &u.version) == want)
        {
            continue;
        }
        out.push(ToolUpdate {
            tool: p.tool,
            current,
            version: p.version.clone(),
            label: p.label.clone(),
            in_place: false,
        });
    }
    out
}

/// The single-copy release when it is newer than the installed `current` (pure).
pub fn newer_single(current: &str, catalog: &[Pkg]) -> Option<ToolUpdate> {
    let p = catalog.first()?;
    (version_key(&p.version) > version_key(current)).then(|| ToolUpdate {
        tool: p.tool,
        current: current.to_string(),
        version: p.version.clone(),
        label: p.label.clone(),
        in_place: true,
    })
}

/// `public const VERSION = '2.8.4';` inside composer.phar (pure).
pub fn composer_version(phar: &[u8]) -> Option<String> {
    let needle = b"const VERSION = '";
    let at = phar.windows(needle.len()).position(|w| w == needle)? + needle.len();
    let rest = &phar[at..phar.len().min(at + 32)];
    let end = rest.iter().position(|&b| b == b'\'')?;
    let v = std::str::from_utf8(&rest[..end]).ok()?;
    (v.contains('.') && v.chars().all(|c| c.is_ascii_digit() || c == '.')).then(|| v.to_string())
}

/// `* @version 6.3.1` in adminer.php's header comment (pure).
pub fn adminer_version(head: &str) -> Option<String> {
    let v = head.split("@version").nth(1)?.split_whitespace().next()?;
    (v.contains('.') && v.chars().all(|c| c.is_ascii_digit() || c == '.')).then(|| v.to_string())
}

/// The installed version of a single-copy tool, if it is there and says which it is.
pub fn single_version(root: &Path, tool: Tool) -> Option<String> {
    let dir = root.join("bin").join(catalog::bin_dir(tool));
    match tool {
        Tool::Composer => composer_version(&std::fs::read(dir.join("composer.phar")).ok()?),
        Tool::Adminer => {
            let text = std::fs::read(dir.join("adminer.php")).ok()?;
            adminer_version(&String::from_utf8_lossy(&text[..text.len().min(2048)]))
        }
        Tool::Mailpit | Tool::Cloudflared => {
            let (exe, arg) = if tool == Tool::Mailpit {
                ("mailpit.exe", "version")
            } else {
                ("cloudflared.exe", "--version")
            };
            let (code, out) = super::post::probe(&dir.join(exe), &[arg], Duration::from_secs(10))?;
            (code == 0)
                .then(|| super::detect::version_from_output(&out))
                .flatten()
        }
        _ => None,
    }
}

// ---- CA bundle ------------------------------------------------------------------------------

/// The CA bundle is checked this often.
pub const CACERT_EVERY_SECS: u64 = 30 * 24 * 60 * 60;

/// A check is due when there has been none, the last one is a month old, or the clock went
/// backwards (pure).
pub fn cacert_due(last: Option<u64>, now: u64) -> bool {
    last.is_none_or(|l| l > now || now - l >= CACERT_EVERY_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::catalog::{Checksum, Layout};

    fn pkg(tool: Tool, version: &str, folder: &str) -> Pkg {
        Pkg {
            tool,
            version: version.into(),
            label: format!("{tool:?} {version}"),
            folder: folder.into(),
            url: String::new(),
            checksum: Checksum::None,
            size: None,
            recommended: false,
            layout: Layout::Flat,
            note: None,
            extra: None,
        }
    }

    #[test]
    fn php_offers_the_newer_patch_on_each_installed_line_only() {
        let cat = [
            pkg(Tool::Php, "8.5.14", "php-8.5.14-nts-Win32-vs17-x64"),
            pkg(Tool::Php, "8.4.28", "php-8.4.28-nts-Win32-vs17-x64"),
            pkg(Tool::Php, "8.3.30", "php-8.3.30-nts-Win32-vs16-x64"),
        ];
        // Laragon's TS build of 8.4 and Pilotlight's NTS 8.5, nothing on 8.3
        let installed = [
            "php-8.5.12-1-nts-Win32-vs17-x64".to_string(),
            "php-8.4.10-Win32-vs17-x64".to_string(),
        ];
        let u = newer_on_line(Tool::Php, &installed, &cat);
        assert_eq!(
            u.iter()
                .map(|u| (u.current.as_str(), u.version.as_str()))
                .collect::<Vec<_>>(),
            [("8.5.12", "8.5.14"), ("8.4.10", "8.4.28")]
        );
        assert!(u.iter().all(|u| !u.in_place));
    }

    #[test]
    fn nothing_when_up_to_date_or_the_newer_one_is_installed() {
        let cat = [
            pkg(Tool::Nginx, "1.30.6", "nginx-1.30.6"),
            pkg(Tool::Nginx, "1.31.2", "nginx-1.31.2"),
        ];
        assert!(newer_on_line(Tool::Nginx, &["nginx-1.30.6".into()], &cat).is_empty());
        // an older copy next to the current one is not a reason to offer anything
        assert!(newer_on_line(
            Tool::Nginx,
            &["nginx-1.30.6".into(), "nginx-1.30.0".into()],
            &cat
        )
        .is_empty());
        // a newer one on the line than the catalog's (built by hand) neither
        assert!(newer_on_line(Tool::Nginx, &["nginx-1.30.9".into()], &cat).is_empty());
        assert_eq!(
            newer_on_line(Tool::Nginx, &["nginx-1.31.0".into()], &cat)[0].version,
            "1.31.2"
        );
    }

    #[test]
    fn node_and_postgres_lines_are_the_major() {
        let cat = [
            pkg(Tool::Node, "24.11.1", "node-v24.11.1-win-x64"),
            pkg(Tool::Node, "22.21.0", "node-v22.21.0-win-x64"),
        ];
        let u = newer_on_line(Tool::Node, &["node-v22.12.0-win-x64".into()], &cat);
        assert_eq!(
            (u.len(), u[0].current.as_str(), u[0].version.as_str()),
            (1, "22.12.0", "22.21.0")
        );
        let cat = [
            pkg(Tool::Postgresql, "18.8", "postgresql-18.8"),
            pkg(Tool::Postgresql, "19.1", "postgresql-19.1"),
        ];
        let u = newer_on_line(
            Tool::Postgresql,
            &["postgresql-18.7".into(), "postgresql-19.0".into()],
            &cat,
        );
        assert_eq!(
            u.iter().map(|u| u.version.as_str()).collect::<Vec<_>>(),
            ["18.8", "19.1"]
        );
    }

    #[test]
    fn mariadb_ignores_mysql_folders() {
        let cat = [
            pkg(Tool::Mariadb, "11.4.9", "mariadb-11.4.9-winx64"),
            pkg(Tool::Mariadb, "12.3.4", "mariadb-12.3.4-winx64"),
        ];
        let installed = [
            "mysql-11.4.0-winx64".to_string(),
            "mariadb-12.3.3-winx64".to_string(),
        ];
        let u = newer_on_line(Tool::Mysql, &installed, &cat);
        assert_eq!(
            (u.len(), u[0].tool, u[0].version.as_str()),
            (1, Tool::Mariadb, "12.3.4")
        );
    }

    #[test]
    fn apache_build_dates_do_not_count() {
        let cat = [pkg(
            Tool::Apache,
            "2.4.71",
            "httpd-2.4.71-261201-Win64-VS18",
        )];
        assert!(newer_on_line(
            Tool::Apache,
            &["httpd-2.4.71-261112-Win64-VS18".into()],
            &cat
        )
        .is_empty());
        assert_eq!(
            newer_on_line(
                Tool::Apache,
                &["httpd-2.4.62-240904-win64-VS17".into()],
                &cat
            )[0]
            .current,
            "2.4.62"
        );
    }

    #[test]
    fn single_copy_tools() {
        let cat = [pkg(Tool::Composer, "2.9.0", "")];
        let u = newer_single("2.8.4", &cat).unwrap();
        assert!(u.in_place);
        assert_eq!((u.current.as_str(), u.version.as_str()), ("2.8.4", "2.9.0"));
        assert!(newer_single("2.9.0", &cat).is_none());
        assert!(newer_single("2.10.0", &cat).is_none());
        assert!(newer_single("2.8.4", &[]).is_none());
    }

    #[test]
    fn versions_read_from_files() {
        assert_eq!(
            composer_version(b"<?php\nclass Composer {\n    public const VERSION = '2.8.4';\n")
                .as_deref(),
            Some("2.8.4")
        );
        // an unbuilt phar has a placeholder
        assert_eq!(
            composer_version(b"const VERSION = '@package_version@';"),
            None
        );
        assert_eq!(composer_version(b"nothing here"), None);
        assert_eq!(
            adminer_version("<?php\n/** Adminer\n* @version 6.3.1\n*/namespace").as_deref(),
            Some("6.3.1")
        );
        assert_eq!(adminer_version("<?php echo 1;"), None);
    }

    #[test]
    fn cacert_check_is_monthly() {
        let now = 1_800_000_000;
        assert!(cacert_due(None, now));
        assert!(!cacert_due(Some(now - 60), now));
        assert!(cacert_due(Some(now - CACERT_EVERY_SECS), now));
        assert!(cacert_due(Some(now + 3600), now));
    }
}
