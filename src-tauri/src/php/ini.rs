//! php.ini per PHP version: create one from `php.ini-development` / `-production`, list the
//! extensions in `ext\` with their state, and switch them on or off. Edits are line based and
//! keep everything else (comments, order, line endings) byte for byte.

use std::path::{Path, PathBuf};

use crate::error::CmdError;
use crate::types::{PhpExtension, PhpIniInfo};
use crate::util::fs::{backup_file, write_atomic};

/// Extensions a new php.ini switches on when their DLL is present: what a Laravel app needs
/// (and what Laragon enables by default).
pub const DEFAULT_EXTENSIONS: &[&str] = &[
    "curl",
    "fileinfo",
    "gd",
    "intl",
    "mbstring",
    "exif",
    "mysqli",
    "openssl",
    "pdo_mysql",
    "pdo_sqlite",
    "sqlite3",
    "sodium",
    "xsl",
    "zip",
];

/// Loaded with `zend_extension=` rather than `extension=`.
const ZEND: &[&str] = &["opcache", "xdebug"];

pub fn is_zend(name: &str) -> bool {
    ZEND.contains(&name)
}

/// `php_curl.dll`, `"curl"`, `curl` -> `curl`. `None` for anything that is not a plain name
/// (paths in the documentation examples, `.so` files, empty values).
pub fn normalise(raw: &str) -> Option<String> {
    let v = raw
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .to_ascii_lowercase();
    let v = v.strip_suffix(".dll").unwrap_or(&v);
    let v = v.strip_prefix("php_").unwrap_or(v);
    (!v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .then(|| v.to_string())
}

/// One `extension=` / `zend_extension=` line. `commented` is a `;` directly before the keyword
/// (documentation lines like `;   extension=modulename` do not count).
#[derive(Debug, PartialEq, Eq)]
struct ExtLine {
    name: String,
    commented: bool,
}

fn ext_line(line: &str) -> Option<ExtLine> {
    let t = line.trim_start();
    let (commented, body) = match t.strip_prefix(';') {
        Some(rest) => (true, rest.trim_start_matches(';')),
        None => (false, t),
    };
    let lower = body.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("zend_extension")
        .or_else(|| lower.strip_prefix("extension"))?;
    let value = rest.trim_start().strip_prefix('=')?;
    // the value ends at whitespace or an inline `;` comment
    let value = value
        .trim_start()
        .split(|c: char| c.is_whitespace() || c == ';')
        .next()?;
    Some(ExtLine {
        name: normalise(value)?,
        commented,
    })
}

/// Extension name -> enabled, for every name the ini mentions (first mention wins the order).
pub fn parse(ini: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for l in ini.lines().filter_map(ext_line) {
        match out.iter_mut().find(|(n, _)| *n == l.name) {
            Some((_, on)) => *on |= !l.commented,
            None => out.push((l.name, !l.commented)),
        }
    }
    out
}

fn eol_of(text: &str) -> &'static str {
    if text.contains("\r\n") || !text.contains('\n') {
        "\r\n"
    } else {
        "\n"
    }
}

/// Switches `name` on or off (pure). On: uncomments its first `;extension=` line, or adds a line
/// after the last extension line (end of file if there is none). Off: comments out every active
/// line. Returns the text unchanged when it is already in that state.
pub fn set_extension(ini: &str, name: &str, enable: bool) -> String {
    let lines: Vec<&str> = ini.split_inclusive('\n').collect();
    let mut out: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    let mine = |i: usize| ext_line(lines[i]).filter(|l| l.name == name);

    if enable {
        if (0..lines.len()).any(|i| mine(i).is_some_and(|l| !l.commented)) {
            return ini.to_string();
        }
        if let Some(i) = (0..lines.len()).find(|&i| mine(i).is_some()) {
            let indent_len = lines[i].len() - lines[i].trim_start().len();
            let rest = lines[i][indent_len..].trim_start_matches(';');
            out[i] = format!("{}{}", &lines[i][..indent_len], rest);
            return out.concat();
        }
        let eol = eol_of(ini);
        let keyword = if is_zend(name) {
            "zend_extension"
        } else {
            "extension"
        };
        let new_line = format!("{keyword}={name}{eol}");
        match (0..lines.len())
            .rev()
            .find(|&i| ext_line(lines[i]).is_some())
        {
            Some(i) => {
                if !out[i].ends_with('\n') {
                    out[i].push_str(eol);
                }
                out.insert(i + 1, new_line);
            }
            None => {
                if out.last().is_some_and(|l| !l.ends_with('\n')) {
                    out.push(eol.to_string());
                }
                out.push(new_line);
            }
        }
        out.concat()
    } else {
        let mut changed = false;
        for i in 0..lines.len() {
            if mine(i).is_some_and(|l| !l.commented) {
                let indent_len = lines[i].len() - lines[i].trim_start().len();
                out[i] = format!("{};{}", &lines[i][..indent_len], &lines[i][indent_len..]);
                changed = true;
            }
        }
        if changed {
            out.concat()
        } else {
            ini.to_string()
        }
    }
}

/// Points `extension_dir` at `ext_dir` (pure): replaces the active line, else uncomments the
/// Windows example (`;extension_dir = "ext"`), else appends one.
pub fn set_extension_dir(ini: &str, ext_dir: &str) -> String {
    let value = format!("extension_dir = \"{}\"", ext_dir.replace('\\', "/"));
    let lines: Vec<&str> = ini.split_inclusive('\n').collect();
    let key = |l: &str, commented: bool| {
        let t = l.trim_start();
        let t = if commented {
            t.strip_prefix(';').map(str::trim_start)
        } else {
            (!t.starts_with(';')).then_some(t)
        };
        t.is_some_and(|t| {
            t.to_ascii_lowercase()
                .strip_prefix("extension_dir")
                .is_some_and(|r| r.trim_start().starts_with('='))
        })
    };
    let pick = lines.iter().position(|l| key(l, false)).or_else(|| {
        lines
            .iter()
            .position(|l| key(l, true) && l.contains("\"ext\""))
    });
    let eol = eol_of(ini);
    let mut out: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    match pick {
        Some(i) => {
            let ending = if lines[i].ends_with("\r\n") {
                "\r\n"
            } else if lines[i].ends_with('\n') {
                "\n"
            } else {
                ""
            };
            out[i] = format!("{value}{ending}");
        }
        None => {
            if out.last().is_some_and(|l| !l.ends_with('\n')) {
                out.push(eol.to_string());
            }
            out.push(format!("{value}{eol}"));
        }
    }
    out.concat()
}

/// Extension names with a DLL in `ext_dir` (`php_<name>.dll`), sorted.
pub fn available(ext_dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(ext_dir) else {
        return Vec::new();
    };
    let mut v: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let f = e.file_name().to_string_lossy().to_ascii_lowercase();
            f.strip_prefix("php_")
                .and_then(|r| r.strip_suffix(".dll"))
                .and_then(normalise)
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

pub fn ini_path(php_dir: &Path) -> PathBuf {
    php_dir.join("php.ini")
}

fn read_text(path: &Path) -> Result<String, CmdError> {
    let bytes = std::fs::read(path)?;
    String::from_utf8(bytes)
        .map_err(|_| CmdError::invalid(format!("{} is not valid UTF-8", path.display())))
}

/// php.ini state of one PHP folder: path, whether it exists, templates, and every extension
/// (DLL present and/or mentioned in the ini).
pub fn info(php_dir: &Path, folder: &str) -> PhpIniInfo {
    let path = ini_path(php_dir);
    let text = read_text(&path).ok();
    let templates = ["development", "production"]
        .into_iter()
        .filter(|t| php_dir.join(format!("php.ini-{t}")).is_file())
        .map(String::from)
        .collect();
    let have = available(&php_dir.join("ext"));
    let mentioned = text.as_deref().map(parse).unwrap_or_default();
    let mut extensions: Vec<PhpExtension> = have
        .iter()
        .map(|n| PhpExtension {
            name: n.clone(),
            enabled: mentioned.iter().any(|(m, on)| m == n && *on),
            available: true,
            zend: is_zend(n),
        })
        .collect();
    for (n, on) in &mentioned {
        if *on && !have.contains(n) {
            // enabled in the ini but no DLL: PHP will warn at startup, show it so it can be turned off
            extensions.push(PhpExtension {
                name: n.clone(),
                enabled: true,
                available: false,
                zend: is_zend(n),
            });
        }
    }
    extensions.sort_by(|a, b| a.name.cmp(&b.name));
    PhpIniInfo {
        folder: folder.to_string(),
        path: path.to_string_lossy().into_owned(),
        exists: text.is_some(),
        templates,
        extensions,
    }
}

/// Creates php.ini from `php.ini-<template>` with `extension_dir` set to this folder's `ext`
/// and [`DEFAULT_EXTENSIONS`] switched on. Refuses to overwrite an existing php.ini.
pub fn create(php_dir: &Path, template: &str) -> Result<(), CmdError> {
    if template != "development" && template != "production" {
        return Err(CmdError::invalid(format!(
            "unknown php.ini template: {template}"
        )));
    }
    let path = ini_path(php_dir);
    if path.exists() {
        return Err(CmdError::invalid(format!(
            "{} already exists",
            path.display()
        )));
    }
    let mut text = read_text(&php_dir.join(format!("php.ini-{template}")))?;
    text = set_extension_dir(&text, &php_dir.join("ext").to_string_lossy());
    let have = available(&php_dir.join("ext"));
    for name in DEFAULT_EXTENSIONS
        .iter()
        .filter(|n| have.iter().any(|h| h == *n))
    {
        text = set_extension(&text, name, true);
    }
    write_atomic(&path, text.as_bytes())?;
    Ok(())
}

/// Switches one extension on or off in php.ini (backup first). Returns the backup, or `None`
/// when nothing had to change.
pub fn toggle(
    php_dir: &Path,
    name: &str,
    enable: bool,
    backups: &Path,
) -> Result<Option<PathBuf>, CmdError> {
    let name = normalise(name)
        .ok_or_else(|| CmdError::invalid(format!("invalid extension name: {name}")))?;
    let path = ini_path(php_dir);
    if !path.is_file() {
        return Err(CmdError::not_found(format!(
            "{} does not exist; create it first",
            path.display()
        )));
    }
    if enable
        && !php_dir
            .join("ext")
            .join(format!("php_{name}.dll"))
            .is_file()
    {
        return Err(CmdError::not_found(format!(
            "ext\\php_{name}.dll is not in this PHP folder"
        )));
    }
    let text = read_text(&path)?;
    let updated = set_extension(&text, &name, enable);
    if updated == text {
        return Ok(None);
    }
    let reason = format!("turning {name} {}", if enable { "on" } else { "off" });
    let backup = backup_file(&path, backups, &reason)?;
    write_atomic(&path, updated.as_bytes())?;
    Ok(Some(backup))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "; docs\r\n;   extension=modulename\r\n; extension=/path/to/extension/mysqli.so\r\n;extension=bz2\r\nextension=curl\r\n;extension=exif      ; Must be after mbstring\r\n;zend_extension=opcache\r\n[Date]\r\n";

    #[test]
    fn normalises_names_and_rejects_paths() {
        assert_eq!(normalise("php_curl.dll").as_deref(), Some("curl"));
        assert_eq!(normalise("\"pdo_mysql\"").as_deref(), Some("pdo_mysql"));
        assert_eq!(normalise("/path/to/extension/mysqli.so"), None);
        assert_eq!(normalise(""), None);
    }

    #[test]
    fn parses_only_real_extension_lines() {
        assert_eq!(
            parse(SAMPLE),
            [
                ("bz2".to_string(), false),
                ("curl".to_string(), true),
                ("exif".to_string(), false),
                ("opcache".to_string(), false)
            ]
        );
    }

    #[test]
    fn enabling_uncomments_in_place_and_keeps_crlf() {
        let out = set_extension(SAMPLE, "exif", true);
        assert!(
            out.contains("\r\nextension=exif      ; Must be after mbstring\r\n"),
            "{out:?}"
        );
        assert_eq!(out.len(), SAMPLE.len() - 1);
        let z = set_extension(SAMPLE, "opcache", true);
        assert!(z.contains("\r\nzend_extension=opcache\r\n"));
        // documentation lines are never touched
        assert!(set_extension(SAMPLE, "modulename", true).contains(";   extension=modulename"));
    }

    #[test]
    fn enabling_an_unknown_one_appends_after_the_last_extension_line() {
        let out = set_extension(SAMPLE, "sodium", true);
        assert!(
            out.contains(";zend_extension=opcache\r\nextension=sodium\r\n[Date]"),
            "{out:?}"
        );
        assert_eq!(set_extension("", "zip", true), "extension=zip\r\n");
        assert_eq!(set_extension("a=1\n", "zip", true), "a=1\nextension=zip\n");
        let xd = set_extension("a=1", "xdebug", true);
        assert_eq!(xd, "a=1\r\nzend_extension=xdebug\r\n");
    }

    #[test]
    fn disabling_comments_out_every_active_line_and_is_idempotent() {
        let twice = "extension=curl\nx=1\n  extension=php_curl.dll\n";
        let out = set_extension(twice, "curl", false);
        assert_eq!(out, ";extension=curl\nx=1\n  ;extension=php_curl.dll\n");
        assert_eq!(set_extension(&out, "curl", false), out);
        assert_eq!(
            set_extension(SAMPLE, "curl", true),
            SAMPLE,
            "already on: unchanged"
        );
    }

    #[test]
    fn extension_dir_replaces_the_windows_example() {
        let tpl = "; On windows:\r\n;extension_dir = \"./\"\r\n;extension_dir = \"ext\"\r\n";
        let out = set_extension_dir(tpl, "C:\\l\\bin\\php\\p\\ext");
        assert_eq!(out, "; On windows:\r\n;extension_dir = \"./\"\r\nextension_dir = \"C:/l/bin/php/p/ext\"\r\n");
        let active = set_extension_dir("extension_dir =  \"C:/old/ext\"\n", "D:\\ext");
        assert_eq!(active, "extension_dir = \"D:/ext\"\n");
        assert_eq!(
            set_extension_dir("x=1", "E:\\ext"),
            "x=1\r\nextension_dir = \"E:/ext\"\r\n"
        );
    }

    #[test]
    fn create_and_toggle_against_a_fake_php_folder() {
        let dir = tempfile::tempdir().unwrap();
        let php = dir.path().join("php-8.4.0-nts");
        std::fs::create_dir_all(php.join("ext")).unwrap();
        for n in ["curl", "mbstring", "zip", "opcache", "bz2"] {
            std::fs::write(php.join("ext").join(format!("php_{n}.dll")), "").unwrap();
        }
        std::fs::write(php.join("php.ini-development"), ";extension_dir = \"ext\"\r\n;extension=bz2\r\n;extension=curl\r\n;extension=mbstring\r\n;zend_extension=opcache\r\n").unwrap();
        let backups = dir.path().join("backups");

        assert!(!info(&php, "p").exists);
        create(&php, "development").unwrap();
        assert!(create(&php, "development").is_err(), "must not overwrite");
        let i = info(&php, "p");
        assert!(i.exists);
        assert_eq!(i.templates, ["development"]);
        let on: Vec<_> = i
            .extensions
            .iter()
            .filter(|e| e.enabled)
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(on, ["curl", "mbstring", "zip"], "defaults that have a DLL");
        assert!(std::fs::read_to_string(ini_path(&php))
            .unwrap()
            .contains("extension_dir = \""));

        assert!(toggle(&php, "opcache", true, &backups).unwrap().is_some());
        assert!(
            toggle(&php, "opcache", true, &backups).unwrap().is_none(),
            "no-op writes nothing"
        );
        assert!(toggle(&php, "nope", true, &backups).is_err(), "no DLL");
        assert!(toggle(&php, "../x", true, &backups).is_err());
        toggle(&php, "curl", false, &backups).unwrap();
        let i = info(&php, "p");
        let get = |n: &str| i.extensions.iter().find(|e| e.name == n).unwrap();
        assert!(get("opcache").enabled && get("opcache").zend);
        assert!(!get("curl").enabled);
    }
}
