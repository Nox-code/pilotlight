//! The Windows hosts file. Pilotlight owns one block between [`BEGIN`] and [`END`] and never edits
//! anything outside it. Writing needs admin rights, so the new file is prepared in PILOTLIGHT_HOME and
//! copied over the real one by an elevated `cmd /c copy` (one UAC prompt, only when the block
//! actually changes).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::error::CmdError;

pub const BEGIN: &str = "# pilotlight begin (managed by Pilotlight's Sites page, do not edit)";
pub const END: &str = "# pilotlight end";

pub fn hosts_path() -> PathBuf {
    crate::util::win::system_dir()
        .join("drivers")
        .join("etc")
        .join("hosts")
}

/// Text with Pilotlight's block removed (pure). Returns `(outside, inside_names)`.
///
/// A BEGIN marker with no END after it (someone deleted the END line) is not a block: only the stray
/// marker line goes, and every line after it stays outside, so the user's own entries are never lost.
fn split(text: &str) -> (Vec<&str>, Vec<String>) {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut outside = Vec::new();
    let mut inside = Vec::new();
    let mut in_block = false;
    for (i, line) in lines.iter().copied().enumerate() {
        let t = line.trim();
        if t == BEGIN {
            in_block = lines[i + 1..].iter().any(|l| l.trim() == END);
        } else if in_block && t == END {
            in_block = false;
        } else if in_block {
            inside.extend(names_on(t));
        } else {
            outside.push(line);
        }
    }
    (outside, inside)
}

/// Host names mapped on one hosts line (lowercased); none for comments and blank lines.
fn names_on(line: &str) -> Vec<String> {
    let data = line.split('#').next().unwrap_or("");
    let mut parts = data.split_whitespace();
    if parts.next().is_none() {
        return Vec::new();
    }
    parts.map(str::to_ascii_lowercase).collect()
}

/// Every name the file maps, inside or outside Pilotlight's block.
pub fn mapped(text: &str) -> HashSet<String> {
    text.lines().flat_map(names_on).collect()
}

/// The hosts text Pilotlight wants (pure): everything outside its block untouched, then a block with
/// the `domains` not already mapped elsewhere in the file. No block at all when that is empty.
pub fn render(text: &str, domains: &[String]) -> String {
    let (outside, _) = split(text);
    let elsewhere: HashSet<String> = outside.iter().flat_map(|l| names_on(l.trim())).collect();
    let mut wanted: Vec<&String> = domains
        .iter()
        .filter(|d| !elsewhere.contains(&d.to_ascii_lowercase()))
        .collect();
    wanted.sort();
    wanted.dedup();
    let eol = if text.contains("\r\n") || !text.contains('\n') {
        "\r\n"
    } else {
        "\n"
    };
    let mut out: String = outside.concat();
    if wanted.is_empty() {
        return out;
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    out.push_str(BEGIN);
    out.push_str(eol);
    for d in wanted {
        out.push_str(&format!("127.0.0.1 {d}{eol}"));
    }
    out.push_str(END);
    out.push_str(eol);
    out
}

/// Where to stage the new hosts file for `cmd /c copy` (pure): the first of `candidates` with no `%`
/// or `!` in it. Inside quotes cmd takes `&`, `^` and the rest literally, but it still expands
/// `%NAME%` (and `!NAME!` where delayed expansion is on in the registry), so a PILOTLIGHT_HOME like
/// `D:\100%PATH%\x` would make it copy from a different path.
fn stage_dir_for(candidates: &[PathBuf]) -> Option<&Path> {
    candidates
        .iter()
        .map(PathBuf::as_path)
        .find(|p| !p.to_string_lossy().contains(['%', '!']))
}

/// Replaces the hosts file with `new_text`: backup into `backups`, stage the file in `stage_dir`
/// (or the temp folder when `stage_dir` has a `%`), copy it over elevated, then confirm the copy
/// landed. `Cancelled` when UAC is declined.
pub fn write_elevated(
    new_text: &str,
    stage_dir: &Path,
    backups: &Path,
    reason: &str,
) -> Result<(), CmdError> {
    // Tests (live ones included) and the e2e harness must never change the machine's real hosts
    // file: a live test once rewrote Pilotlight's block with its scratch sites.
    crate::util::sandbox::guard("writing the hosts file")?;
    let target = hosts_path();
    crate::util::fs::backup_file(&target, backups, reason)?;
    let candidates = [
        stage_dir.to_path_buf(),
        std::env::temp_dir().join("pilotlight"),
    ];
    let stage_dir = stage_dir_for(&candidates).ok_or_else(|| {
        CmdError::invalid(
            "cannot write the hosts file: both the Pilotlight folder and the temp folder have a % \
             or ! in their path, which the elevated copy would misread",
        )
    })?;
    std::fs::create_dir_all(stage_dir)?;
    let staged = stage_dir.join("hosts.pilotlight-new");
    std::fs::write(&staged, new_text.as_bytes())?;
    let params = format!(
        "/c copy /y \"{}\" \"{}\"",
        staged.display(),
        target.display()
    );
    let cmd = crate::util::win::system_dir().join("cmd.exe");
    let result = crate::util::win::run_elevated(&cmd, &params, std::time::Duration::from_secs(60));
    let _ = std::fs::remove_file(&staged);
    result?;
    let now = std::fs::read(&target)
        .map_err(|e| CmdError::Io(format!("cannot read the hosts file back: {e}")))?;
    if now != new_text.as_bytes() {
        return Err(CmdError::win32(
            "the hosts file did not change; security software may be protecting it (check Windows Security's protection history)",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LARAGON: &str = "127.0.0.1\tmailpit\t# Manual\r\n127.0.0.1      ally.test            #laragon magic!   \r\n";

    #[test]
    fn staging_skips_a_folder_with_a_percent_sign() {
        let home = PathBuf::from(r"D:\100%PATH%\Pilotlight");
        let temp = PathBuf::from(r"C:\Users\me\AppData\Local\Temp\pilotlight");
        let plain = PathBuf::from(r"D:\R&D ^stuff\Pilotlight");
        assert_eq!(
            stage_dir_for(&[home.clone(), temp.clone()]),
            Some(temp.as_path())
        );
        assert_eq!(
            stage_dir_for(&[plain.clone(), temp]),
            Some(plain.as_path()),
            "& and ^ are literal inside cmd's quotes"
        );
        assert_eq!(stage_dir_for(&[home]), None);
        assert_eq!(stage_dir_for(&[PathBuf::from(r"D:\wow!\Pilotlight")]), None);
    }

    #[test]
    fn mapped_names_skip_comments() {
        let m = mapped(LARAGON);
        assert!(m.contains("mailpit") && m.contains("ally.test"));
        assert!(!m.contains("manual") && !m.contains("#laragon"));
    }

    #[test]
    fn render_adds_a_block_for_names_not_mapped_elsewhere() {
        let out = render(
            LARAGON,
            &[
                "ally.test".into(),
                "people.test".into(),
                "banking.test".into(),
            ],
        );
        assert_eq!(
            out,
            format!(
                "{LARAGON}{BEGIN}\r\n127.0.0.1 banking.test\r\n127.0.0.1 people.test\r\n{END}\r\n"
            )
        );
        // idempotent, and replaces (not duplicates) the block
        assert_eq!(
            render(
                &out,
                &[
                    "ally.test".into(),
                    "people.test".into(),
                    "banking.test".into()
                ]
            ),
            out
        );
        let fewer = render(&out, &["people.test".into()]);
        assert_eq!(
            fewer,
            format!("{LARAGON}{BEGIN}\r\n127.0.0.1 people.test\r\n{END}\r\n")
        );
        // nothing wanted: the block disappears, the rest is byte-identical
        assert_eq!(render(&fewer, &[]), LARAGON);
    }

    #[test]
    fn a_begin_marker_without_end_keeps_the_lines_after_it() {
        let broken = format!("{LARAGON}{BEGIN}\r\n127.0.0.1 old.test\r\n10.0.0.5 nas.lan\r\n");
        let out = render(&broken, &["new.test".into()]);
        // the stray marker goes; nothing after it is dropped
        assert_eq!(
            out,
            format!(
                "{LARAGON}127.0.0.1 old.test\r\n10.0.0.5 nas.lan\r\n{BEGIN}\r\n127.0.0.1 new.test\r\n{END}\r\n"
            )
        );
        assert!(mapped(&out).contains("nas.lan"));
        // and a name the user still has outside isn't added again
        assert_eq!(
            render(&broken, &["old.test".into()]),
            format!("{LARAGON}127.0.0.1 old.test\r\n10.0.0.5 nas.lan\r\n")
        );
    }

    #[test]
    fn render_keeps_lf_files_lf_and_adds_a_missing_newline() {
        assert_eq!(
            render("a b\n", &["x.test".into()]),
            format!("a b\n{BEGIN}\n127.0.0.1 x.test\n{END}\n")
        );
        assert_eq!(
            render("1.2.3.4 h", &["x.test".into()]),
            format!("1.2.3.4 h\r\n{BEGIN}\r\n127.0.0.1 x.test\r\n{END}\r\n")
        );
    }
}
