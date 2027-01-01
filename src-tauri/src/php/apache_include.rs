//! Standalone mode: detect and add the `IncludeOptional` line that pulls Pilotlight's generated
//! apache-php.conf into Apache's main config.

use std::path::{Path, PathBuf};

use crate::error::CmdError;
use crate::types::ApacheIncludeStatus;
use crate::util::fs::{backup_file, write_atomic};
use crate::util::paths::same_path;

/// `{root}\etc\pilotlight\apache-php.conf`.
pub fn include_path(root: &Path) -> PathBuf {
    root.join("etc").join("pilotlight").join("apache-php.conf")
}

/// The argument of an `Include`/`IncludeOptional` directive on this line, if it is one.
pub(crate) fn include_arg(line: &str) -> Option<String> {
    let t = line.trim_start();
    if t.starts_with('#') {
        return None;
    }
    let (word, rest) = t.split_once(|c: char| c.is_whitespace())?;
    if !word.eq_ignore_ascii_case("include") && !word.eq_ignore_ascii_case("includeoptional") {
        return None;
    }
    let rest = rest.trim_start();
    if let Some(q) = rest.strip_prefix('"') {
        q.split_once('"').map(|(a, _)| a.to_string())
    } else {
        rest.split_whitespace().next().map(str::to_string)
    }
}

/// True if any non-comment `Include`/`IncludeOptional` line names `include_path` (normalised compare).
pub fn content_includes(content: &str, include_path: &str) -> bool {
    content
        .lines()
        .filter_map(include_arg)
        .any(|a| same_path(&a, include_path))
}

pub fn status(main_config: Option<&Path>, include_path: &Path) -> ApacheIncludeStatus {
    let inc = include_path.to_string_lossy().into_owned();
    let included = main_config
        .and_then(|m| std::fs::read(m).ok())
        .map(|b| content_includes(&String::from_utf8_lossy(&b), &inc))
        .unwrap_or(false);
    ApacheIncludeStatus {
        main_config: main_config.map(|m| m.to_string_lossy().into_owned()),
        include_path: inc,
        included,
    }
}

/// The text to append (pure): matches the file's line ending (CRLF when ambiguous/empty), and
/// starts on a fresh line.
pub fn append_text(existing: &str, include_path: &str) -> String {
    let eol = if existing.contains("\r\n") || !existing.contains('\n') {
        "\r\n"
    } else {
        "\n"
    };
    let line = format!("IncludeOptional \"{}\"", include_path.replace('\\', "/"));
    let mut out = String::new();
    if !existing.is_empty() && !existing.ends_with('\n') {
        out.push_str(eol);
    }
    out.push_str(eol);
    out.push_str("# Added by Pilotlight");
    out.push_str(eol);
    out.push_str(&line);
    out.push_str(eol);
    out
}

/// Adds the Include line if missing (backup first, atomic write). Idempotent. Returns the new
/// status and the backup path when something was written. Rendering the template so the include
/// target exists is the caller's job (`hooks::apply_template`).
pub fn ensure(
    main_config: &Path,
    include_path: &Path,
    backups_dir: &Path,
) -> Result<(ApacheIncludeStatus, Option<PathBuf>), CmdError> {
    if !main_config.is_file() {
        return Err(CmdError::not_found(format!(
            "Apache main config not found: {}",
            main_config.display()
        )));
    }
    let bytes = std::fs::read(main_config)?;
    let text = String::from_utf8(bytes)
        .map_err(|_| CmdError::invalid(format!("{} is not valid UTF-8", main_config.display())))?;
    let inc = include_path.to_string_lossy().into_owned();
    if content_includes(&text, &inc) {
        return Ok((status(Some(main_config), include_path), None));
    }
    let backup = backup_file(main_config, backups_dir, "adding an include")?;
    let mut new = text;
    let add = append_text(&new, &inc);
    new.push_str(&add);
    write_atomic(main_config, new.as_bytes())?;
    Ok((status(Some(main_config), include_path), Some(backup)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INC: &str = "C:\\pilotlight\\etc\\pilotlight\\apache-php.conf";

    #[test]
    fn detects_include_and_includeoptional_with_normalised_paths() {
        assert!(content_includes(
            "Include \"C:/pilotlight/etc/pilotlight/apache-php.conf\"\r\n",
            INC
        ));
        assert!(content_includes(
            "  includeoptional \"c:/PILOTLIGHT/etc/pilotlight/apache-php.conf\"",
            INC
        ));
        assert!(content_includes(
            "IncludeOptional C:/pilotlight/etc/pilotlight/apache-php.conf",
            INC
        ));
        assert!(!content_includes(
            "# Include \"C:/pilotlight/etc/pilotlight/apache-php.conf\"",
            INC
        ));
        assert!(!content_includes(
            "Include \"C:/pilotlight/etc/pilotlight/other.conf\"",
            INC
        ));
        assert!(!content_includes(
            "ServerRoot \"C:/pilotlight/etc/pilotlight/apache-php.conf\"",
            INC
        ));
        assert!(!content_includes("", INC));
    }

    #[test]
    fn append_matches_line_ending() {
        let crlf = append_text("Listen 80\r\n", INC);
        assert_eq!(crlf, "\r\n# Added by Pilotlight\r\nIncludeOptional \"C:/pilotlight/etc/pilotlight/apache-php.conf\"\r\n");
        let lf = append_text("Listen 80\n", INC);
        assert_eq!(lf, "\n# Added by Pilotlight\nIncludeOptional \"C:/pilotlight/etc/pilotlight/apache-php.conf\"\n");
        let no_nl = append_text("Listen 80", INC);
        assert!(no_nl.starts_with("\r\n\r\n# Added"));
    }

    #[test]
    fn ensure_is_idempotent_keeps_crlf_and_backs_up() {
        let dir = tempfile::tempdir().unwrap();
        let conf = dir.path().join("httpd.conf");
        let original = "ServerRoot \"C:/pilotlight/bin/apache\"\r\nListen 80\r\n";
        std::fs::write(&conf, original).unwrap();
        let inc = Path::new(INC);
        let bk = dir.path().join("bk");

        let before = status(Some(&conf), inc);
        assert!(!before.included);
        assert_eq!(before.include_path, INC);

        let (st, backup) = ensure(&conf, inc, &bk).unwrap();
        assert!(st.included);
        assert_eq!(std::fs::read_to_string(backup.unwrap()).unwrap(), original);
        let after = std::fs::read_to_string(&conf).unwrap();
        assert!(after.starts_with(original));
        assert!(
            after.ends_with("IncludeOptional \"C:/pilotlight/etc/pilotlight/apache-php.conf\"\r\n")
        );
        assert!(
            !after.replace("\r\n", "").contains('\n'),
            "no bare LF introduced"
        );

        let (st2, backup2) = ensure(&conf, inc, &bk).unwrap();
        assert!(st2.included && backup2.is_none());
        assert_eq!(std::fs::read_to_string(&conf).unwrap(), after);
        assert_eq!(after.matches("IncludeOptional").count(), 1);
    }

    #[test]
    fn missing_main_config() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope.conf");
        assert!(!status(Some(&missing), Path::new(INC)).included);
        assert!(!status(None, Path::new(INC)).included);
        assert!(ensure(&missing, Path::new(INC), dir.path()).is_err());
    }
}
