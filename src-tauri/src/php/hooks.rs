//! php_hooks: rewrite the PHP folder segment in any file, or render a template. Pure functions
//! plus thin IO wrappers that back up first and write atomically.

use std::path::{Path, PathBuf};

use crate::error::CmdError;
use crate::util::fs::{backup_file, write_atomic};

/// Rewritten content plus how many `{php_root}/<folder>` occurrences were found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewritten {
    pub content: String,
    pub replaced: usize,
}

fn is_segment_end(b: u8) -> bool {
    matches!(
        b,
        b'/' | b'\\' | b'"' | b'\'' | b';' | b'\r' | b'\n' | b' ' | b'\t'
    )
}

/// Lowercased ASCII, backslashes turned into slashes. Byte length is preserved, so offsets in
/// the result are valid offsets in the input.
fn fold(s: &str) -> String {
    let bytes: Vec<u8> = s
        .bytes()
        .map(|b| {
            if b == b'\\' {
                b'/'
            } else {
                b.to_ascii_lowercase()
            }
        })
        .collect();
    // Only ASCII bytes were changed, so UTF-8 validity is preserved.
    String::from_utf8(bytes).unwrap_or_default()
}

/// The search needle: `php_root` folded exactly like the haystack (ASCII-only lowercase, `/`
/// separators, repeated separators collapsed). Unicode is NOT lowercased: that would make the
/// needle differ from the haystack for non-ASCII roots such as `C:\Users\Ödön\laragon`.
fn needle(php_root: &str) -> String {
    let folded = fold(php_root.trim().trim_matches('"').trim());
    let mut out = String::with_capacity(folded.len() + 1);
    for (i, c) in folded.chars().enumerate() {
        if c == '/' && out.ends_with('/') && i > 1 {
            continue;
        }
        out.push(c);
    }
    format!("{}/", out.trim_end_matches('/'))
}

/// The one folder-name rule used by the PHP switch and by the hooks: a single plain segment.
pub fn check_folder(folder: &str) -> Result<(), CmdError> {
    if folder.is_empty()
        || folder == "."
        || folder == ".."
        || folder.contains(':')
        || folder.chars().any(char::is_control)
        || folder.bytes().any(is_segment_end)
    {
        return Err(CmdError::invalid(format!(
            "invalid PHP folder name: {folder:?}"
        )));
    }
    Ok(())
}

/// Replaces the folder segment after `{php_root}/` (either slash form, any case) with `folder`
/// everywhere in `content`. Every other byte (CRLF included) is untouched. Errors if nothing
/// matched. Idempotent: `replaced` counts matches, not changes.
pub fn rewrite(content: &str, php_root: &str, folder: &str) -> Result<Rewritten, CmdError> {
    check_folder(folder)?;
    let needle = needle(php_root);
    let hay = fold(content);
    let bytes = content.as_bytes();
    let mut out = String::with_capacity(content.len() + 16);
    let mut cursor = 0;
    let mut replaced = 0;
    for (at, _) in hay.match_indices(&needle) {
        let seg_start = at + needle.len();
        if at < cursor {
            continue;
        }
        let seg_end = bytes[seg_start..]
            .iter()
            .position(|&b| is_segment_end(b))
            .map_or(bytes.len(), |p| seg_start + p);
        if seg_end == seg_start {
            continue; // `{php_root}/` with no folder after it
        }
        out.push_str(&content[cursor..seg_start]);
        out.push_str(folder);
        cursor = seg_end;
        replaced += 1;
    }
    if replaced == 0 {
        return Err(CmdError::invalid(format!(
            "no `{}<folder>` reference found to rewrite",
            needle
        )));
    }
    out.push_str(&content[cursor..]);
    Ok(Rewritten {
        content: out,
        replaced,
    })
}

/// The PHP folder currently referenced after `{php_root}/` (first occurrence), if any.
pub fn current(content: &str, php_root: &str) -> Option<String> {
    let needle = needle(php_root);
    let hay = fold(content);
    let bytes = content.as_bytes();
    for (at, _) in hay.match_indices(&needle) {
        let s = at + needle.len();
        let e = bytes[s..]
            .iter()
            .position(|&b| is_segment_end(b))
            .map_or(bytes.len(), |p| s + p);
        if e > s {
            return Some(content[s..e].to_string());
        }
    }
    None
}

/// Renders a template: `{php_dir}` and `{root}` (both with forward slashes). Any other text,
/// including other braces such as Apache's `${VAR}`, is left as is.
pub fn render_template(tpl: &str, root: &str, php_dir: &str) -> String {
    let fwd = |s: &str| {
        s.trim()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_string()
    };
    tpl.replace("{php_dir}", &fwd(php_dir))
        .replace("{root}", &fwd(root))
}

fn read_text(path: &Path) -> Result<String, CmdError> {
    let bytes = std::fs::read(path)?;
    String::from_utf8(bytes)
        .map_err(|_| CmdError::invalid(format!("{} is not valid UTF-8", path.display())))
}

/// Dry run of a rewrite hook: reads `file` and rewrites it in memory. Touches nothing.
pub fn preflight_rewrite(file: &Path, php_root: &str, folder: &str) -> Result<(), CmdError> {
    rewrite(&read_text(file)?, php_root, folder).map(|_| ())
}

/// Dry run of a template hook: the template must be readable (rendering itself cannot fail).
pub fn preflight_template(template: &Path, root: &str, php_dir: &str) -> Result<(), CmdError> {
    render_template(&read_text(template)?, root, php_dir);
    Ok(())
}

/// Result of a hook run: how many references were rewritten (0 for templates) and the backup.
#[derive(Debug, Clone)]
pub struct HookOutcome {
    pub replaced: usize,
    pub backup: Option<PathBuf>,
}

/// `kind = "rewrite"`: back up `file`, then atomically write the rewritten content.
pub fn apply_rewrite(
    file: &Path,
    php_root: &str,
    folder: &str,
    backups_dir: &Path,
) -> Result<HookOutcome, CmdError> {
    let text = read_text(file)?;
    let r = rewrite(&text, php_root, folder)?; // errors before anything is touched
    let backup = backup_file(file, backups_dir, &format!("switching PHP to {folder}"))?;
    write_atomic(file, r.content.as_bytes())?;
    Ok(HookOutcome {
        replaced: r.replaced,
        backup: Some(backup),
    })
}

/// `kind = "template"`: render `template` to `output` (backing up an existing output first).
pub fn apply_template(
    template: &Path,
    output: &Path,
    root: &str,
    php_dir: &str,
    backups_dir: &Path,
) -> Result<HookOutcome, CmdError> {
    let tpl = read_text(template)?;
    let rendered = render_template(&tpl, root, php_dir);
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let backup = if output.exists() {
        Some(backup_file(output, backups_dir, "switching PHP")?)
    } else {
        None
    };
    write_atomic(output, rendered.as_bytes())?;
    Ok(HookOutcome {
        replaced: 0,
        backup,
    })
}

/// Current PHP folder referenced by a hook's file (rewrite target or rendered output), if it exists.
pub fn file_version(file: &Path, php_root: &str) -> Option<String> {
    read_text(file).ok().and_then(|t| current(&t, php_root))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "C:\\laragon\\bin\\php";

    #[test]
    fn rewrites_both_slash_forms_case_insensitively() {
        let c = "A \"c:\\LARAGON\\bin\\PHP\\php-8.3\\php-cgi.exe\"\r\nB C:/laragon/bin/php/php-8.3;C:/Windows\r\n";
        let r = rewrite(c, ROOT, "php-8.4.8").unwrap();
        assert_eq!(r.replaced, 2);
        assert_eq!(
            r.content,
            "A \"c:\\LARAGON\\bin\\PHP\\php-8.4.8\\php-cgi.exe\"\r\nB C:/laragon/bin/php/php-8.4.8;C:/Windows\r\n"
        );
    }

    #[test]
    fn zero_matches_is_an_error() {
        assert!(rewrite("nothing here", ROOT, "php-8.4").is_err());
        assert!(rewrite("C:/laragon/bin/php/", ROOT, "php-8.4").is_err());
        assert!(rewrite("C:/laragon/bin/phpx/php-8.3", ROOT, "php-8.4").is_err());
    }

    #[test]
    fn rejects_bad_folder_names() {
        assert!(rewrite("C:/laragon/bin/php/a", ROOT, "").is_err());
        assert!(rewrite("C:/laragon/bin/php/a", ROOT, "a/b").is_err());
        assert!(rewrite("C:/laragon/bin/php/a", ROOT, "a\"b").is_err());
    }

    #[test]
    fn preflight_rewrite_errors_without_a_reference_and_touches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("fcgid.conf");
        std::fs::write(&f, "nothing here").unwrap();
        assert!(preflight_rewrite(&f, ROOT, "php-8.4").is_err());
        assert!(preflight_rewrite(&dir.path().join("missing.conf"), ROOT, "php-8.4").is_err());
        std::fs::write(&f, "C:/laragon/bin/php/php-8.3").unwrap();
        assert!(preflight_rewrite(&f, ROOT, "php-8.4").is_ok());
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "C:/laragon/bin/php/php-8.3"
        );
        assert!(preflight_template(&dir.path().join("missing.tpl"), "C:/k", "C:/k/php").is_err());
    }

    #[test]
    fn folder_rule_is_shared() {
        for bad in ["", ".", "..", "a b", "a;b", "a:b", "a\\b", "a/b", "a\"b"] {
            assert!(check_folder(bad).is_err(), "{bad}");
        }
        assert!(check_folder("php-8.4.0-nts").is_ok());
    }

    #[test]
    fn non_ascii_roots_match() {
        let root = "C:\\Users\\Ödön\\laragon\\bin\\php";
        let c = "P \"C:/Users/Ödön/LARAGON/bin/php/php-8.3\\php-cgi.exe\"";
        let r = rewrite(c, root, "php-8.4").unwrap();
        assert_eq!(
            r.content,
            "P \"C:/Users/Ödön/LARAGON/bin/php/php-8.4\\php-cgi.exe\""
        );
        assert_eq!(current(c, root).as_deref(), Some("php-8.3"));
    }

    #[test]
    fn current_reads_first_folder() {
        assert_eq!(
            current("x C:/laragon/bin/php/php-8.4.8;y", ROOT).as_deref(),
            Some("php-8.4.8")
        );
        assert_eq!(current("x", ROOT), None);
    }

    #[test]
    fn template_renders_known_placeholders_only() {
        let t = "PHPRC \"{php_dir}\"\nLoad \"{root}/etc/pilotlight/m.so\"\nInclude ${SRVROOT}/x {other}\n";
        let r = render_template(t, "C:\\pilotlight\\", "C:\\pilotlight\\bin\\php\\php-8.3");
        assert_eq!(r, "PHPRC \"C:/pilotlight/bin/php/php-8.3\"\nLoad \"C:/pilotlight/etc/pilotlight/m.so\"\nInclude ${SRVROOT}/x {other}\n");
    }

    #[test]
    fn apply_rewrite_backs_up_and_writes() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.conf");
        std::fs::write(&f, "P C:/laragon/bin/php/php-8.3\r\n").unwrap();
        let o = apply_rewrite(&f, ROOT, "php-8.4", &dir.path().join("bk")).unwrap();
        assert_eq!(o.replaced, 1);
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "P C:/laragon/bin/php/php-8.4\r\n"
        );
        assert_eq!(
            std::fs::read_to_string(o.backup.unwrap()).unwrap(),
            "P C:/laragon/bin/php/php-8.3\r\n"
        );
        assert_eq!(file_version(&f, ROOT).as_deref(), Some("php-8.4"));
    }

    #[test]
    fn apply_rewrite_with_no_match_leaves_file_and_makes_no_backup() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a.conf");
        std::fs::write(&f, "nothing").unwrap();
        assert!(apply_rewrite(&f, ROOT, "php-8.4", &dir.path().join("bk")).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "nothing");
        assert!(!dir.path().join("bk").exists());
    }

    #[test]
    fn apply_template_writes_output_and_backs_up_existing() {
        let dir = tempfile::tempdir().unwrap();
        let tpl = dir.path().join("t.tpl");
        std::fs::write(&tpl, "PHPRC \"{php_dir}\"\n").unwrap();
        let out = dir
            .path()
            .join("etc")
            .join("pilotlight")
            .join("apache-php.conf");
        let bk = dir.path().join("bk");
        let o1 = apply_template(
            &tpl,
            &out,
            "C:\\pilotlight",
            "C:\\pilotlight\\bin\\php\\php-8.3",
            &bk,
        )
        .unwrap();
        assert!(o1.backup.is_none());
        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            "PHPRC \"C:/pilotlight/bin/php/php-8.3\"\n"
        );
        let o2 = apply_template(
            &tpl,
            &out,
            "C:\\pilotlight",
            "C:\\pilotlight\\bin\\php\\php-8.4",
            &bk,
        )
        .unwrap();
        assert!(o2.backup.is_some());
        assert_eq!(
            file_version(&out, "C:\\pilotlight\\bin\\php").as_deref(),
            Some("php-8.4")
        );
    }
}
