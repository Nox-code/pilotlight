//! Opening paths, Pilotlight's project pages and the user guide's web links.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use crate::error::{CmdError, CmdResult};

/// What `open_path` is willing to do with a target.
#[derive(Debug, PartialEq, Eq)]
pub enum OpenKind {
    Url,
    Dir,
    File,
}

/// Only `http://127.0.0.1[:port][/path]` and `http://localhost[:port][/path]` URLs, existing
/// directories and existing files. `exists` is injectable for tests: `(is_dir, is_file)`.
pub fn classify_target(target: &str, exists: &dyn Fn(&str) -> (bool, bool)) -> CmdResult<OpenKind> {
    let t = target.trim();
    if t.is_empty() || t.chars().any(char::is_control) {
        return Err(CmdError::invalid("empty or malformed target"));
    }
    if let Some(rest) = t.strip_prefix("http://") {
        let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..host_end];
        let (host, port) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        let host_ok = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1";
        let port_ok = port.is_none_or(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
        let safe = t
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$'()*+,;=%".contains(&b));
        return if host_ok && port_ok && safe {
            Ok(OpenKind::Url)
        } else {
            Err(CmdError::invalid(
                "only http://127.0.0.1 and http://localhost URLs can be opened",
            ))
        };
    }
    if t.contains("://") {
        return Err(CmdError::invalid(
            "only local folders, files and http://127.0.0.1 / http://localhost URLs can be opened",
        ));
    }
    match exists(t) {
        (true, _) => Ok(OpenKind::Dir),
        (_, true) => Ok(OpenKind::File),
        _ => Err(CmdError::not_found(format!("{t} does not exist"))),
    }
}

#[tauri::command]
pub async fn open_path(target: String) -> CmdResult<()> {
    tauri::async_runtime::spawn_blocking(move || open_path_blocking(&target))
        .await
        .map_err(|e| CmdError::Io(format!("background task failed: {e}")))?
}

/// What explorer is given for `target` (pure). Folders and files get backslashes: explorer doesn't
/// understand `C:/stack/logs` (paths read from Apache's, Nginx's or MySQL's own config use forward
/// slashes) and opens its default folder, Documents, instead.
pub fn explorer_target(kind: &OpenKind, target: &str) -> String {
    let t = target.trim();
    match kind {
        OpenKind::Url => t.to_string(),
        OpenKind::Dir | OpenKind::File => crate::ops::win_path(Path::new(t)),
    }
}

fn open_path_blocking(target: &str) -> CmdResult<()> {
    let kind = classify_target(target, &|p| {
        let p = Path::new(p);
        (p.is_dir(), p.is_file())
    })?;
    let t = explorer_target(&kind, target);
    let sysroot =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let mut cmd = std::process::Command::new(sysroot.join("explorer.exe"));
    match kind {
        // explorer parses its own command line: the quotes must reach it verbatim
        OpenKind::File => cmd.raw_arg(format!("/select,\"{t}\"")),
        OpenKind::Dir | OpenKind::Url => cmd.arg(&t),
    };
    if crate::util::sandbox::intercept(&cmd) {
        return Ok(());
    }
    cmd.spawn()
        .map_err(|e| CmdError::win32(format!("cannot open {t}: {e}")))?;
    Ok(())
}

/// Pilotlight's own pages on GitHub. Unlike [`open_path`], the page never supplies the URL: it can only
/// pick one of these, so a link in the UI can't be turned into "open any website".
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectPage {
    Home,
    Releases,
    NewIssue,
}

/// The URL for a [`ProjectPage`] (pure). The repository comes from Cargo.toml's `repository`.
pub fn project_page_url(page: ProjectPage) -> String {
    let repo = env!("CARGO_PKG_REPOSITORY").trim_end_matches('/');
    match page {
        ProjectPage::Home => repo.to_string(),
        ProjectPage::Releases => format!("{repo}/releases"),
        ProjectPage::NewIssue => format!("{repo}/issues/new/choose"),
    }
}

#[tauri::command]
pub async fn open_project_page(page: ProjectPage) -> CmdResult<()> {
    open_in_browser(&project_page_url(page))
}

/// Sites the user guide (docs/) links to. Help opens a guide's web link only when its host is one of
/// these, so the command can't be used to open any website. A test checks every link in docs/.
const DOC_LINK_HOSTS: &[&str] = &["github.com", "mailpit.axllent.org"];

/// Whether Help may open `url` (pure): https, a host from [`DOC_LINK_HOSTS`], and on github.com only
/// Pilotlight's own repository. No user info, no port, only URL-safe characters.
pub fn doc_link_allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    if !url
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$'()*+,;=%".contains(&b))
    {
        return false;
    }
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(host_end);
    if host.contains(['@', ':']) || !DOC_LINK_HOSTS.iter().any(|h| host.eq_ignore_ascii_case(h)) {
        return false;
    }
    if host.eq_ignore_ascii_case("github.com") {
        let repo = env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://github.com");
        return path == repo
            || path.starts_with(&format!("{repo}/"))
            || path.starts_with(&format!("{repo}#"));
    }
    true
}

/// Opens a web link from the user guide in the browser (see [`doc_link_allowed`]).
#[tauri::command]
pub async fn open_doc_link(url: String) -> CmdResult<()> {
    if !doc_link_allowed(&url) {
        return Err(CmdError::invalid(format!(
            "Help can't open {url}: it isn't one of the user guide's sites"
        )));
    }
    open_in_browser(&url)
}

/// Hands an https URL to Windows, which opens it in the default browser (recorded in sandbox mode).
fn open_in_browser(url: &str) -> CmdResult<()> {
    let sysroot =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from);
    let mut cmd = std::process::Command::new(sysroot.join("explorer.exe"));
    cmd.arg(url);
    if crate::util::sandbox::intercept(&cmd) {
        return Ok(());
    }
    cmd.spawn()
        .map_err(|e| CmdError::win32(format!("cannot open {url}: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_pages_are_fixed_github_urls() {
        assert_eq!(
            project_page_url(ProjectPage::Home),
            "https://github.com/Nox-code/pilotlight"
        );
        assert_eq!(
            project_page_url(ProjectPage::Releases),
            "https://github.com/Nox-code/pilotlight/releases"
        );
        assert_eq!(
            project_page_url(ProjectPage::NewIssue),
            "https://github.com/Nox-code/pilotlight/issues/new/choose"
        );
        assert!(serde_json::from_str::<ProjectPage>("\"https://evil.example\"").is_err());
        assert_eq!(
            serde_json::from_str::<ProjectPage>("\"newIssue\"").unwrap(),
            ProjectPage::NewIssue
        );
    }

    #[test]
    fn doc_links_only_open_the_guides_sites() {
        for ok in [
            "https://mailpit.axllent.org",
            "https://mailpit.axllent.org/docs/",
            "https://github.com/Nox-code/pilotlight",
            "https://github.com/Nox-code/pilotlight/releases",
            "https://GitHub.com/Nox-code/pilotlight/blob/main/docs/reference.md#updating",
        ] {
            assert!(doc_link_allowed(ok), "{ok}");
        }
        for bad in [
            "http://mailpit.axllent.org",
            "https://evil.example",
            "https://mailpit.axllent.org.evil.example/",
            "https://evil.example@mailpit.axllent.org/",
            "https://mailpit.axllent.org:8443/",
            "https://github.com/someone-else/repo",
            "https://github.com/Nox-code/pilotlight-fake",
            "https://mailpit.axllent.org/a b",
            "file:///C:/Windows/notepad.exe",
            "",
        ] {
            assert!(!doc_link_allowed(bad), "{bad}");
        }
    }

    /// Every web link in the user guide must open from Help: a new site in docs/ goes in DOC_LINK_HOSTS.
    #[test]
    fn every_web_link_in_the_guide_is_allowed() {
        let docs = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("docs");
        let mut checked = 0;
        for entry in std::fs::read_dir(&docs).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "md") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for (i, _) in text.match_indices("](https://") {
                let url = &text[i + 2..];
                let url = &url[..url.find(')').unwrap()];
                assert!(
                    doc_link_allowed(url),
                    "{}: Help can't open {url}",
                    path.display()
                );
                checked += 1;
            }
        }
        assert!(checked >= 2, "found only {checked} web links in docs/");
    }

    fn fs(p: &str) -> (bool, bool) {
        match p {
            "C:\\dir" => (true, false),
            "C:\\dir\\a.log" => (false, true),
            _ => (false, false),
        }
    }

    #[test]
    fn explorer_gets_backslashes_for_folders_and_files() {
        assert_eq!(
            explorer_target(&OpenKind::Dir, " C:/stack/bin/nginx/nginx-1.30.6/logs "),
            r"C:\stack\bin\nginx\nginx-1.30.6\logs"
        );
        assert_eq!(
            explorer_target(&OpenKind::File, r"C:/stack/data/mysql-8\PC.err"),
            r"C:\stack\data\mysql-8\PC.err"
        );
        assert_eq!(
            explorer_target(&OpenKind::Dir, r"C:\Users\me\Pilotlight\logs"),
            r"C:\Users\me\Pilotlight\logs"
        );
        assert_eq!(
            explorer_target(&OpenKind::Url, "http://127.0.0.1:8025/"),
            "http://127.0.0.1:8025/"
        );
    }

    #[test]
    fn open_path_allows_only_local_targets() {
        assert_eq!(
            classify_target("http://127.0.0.1:8025/", &fs).unwrap(),
            OpenKind::Url
        );
        assert_eq!(
            classify_target("http://localhost", &fs).unwrap(),
            OpenKind::Url
        );
        assert_eq!(
            classify_target("http://localhost:80/x?y=1", &fs).unwrap(),
            OpenKind::Url
        );
        assert_eq!(classify_target("C:\\dir", &fs).unwrap(), OpenKind::Dir);
        assert_eq!(
            classify_target("C:\\dir\\a.log", &fs).unwrap(),
            OpenKind::File
        );
        for bad in [
            "http://evil.com",
            "http://localhost.evil.com/",
            "http://127.0.0.1.evil.com/",
            "http://localhost:80@evil.com/",
            "https://localhost/",
            "file:///C:/Windows/notepad.exe",
            "ms-msdt:/id",
            "http://127.0.0.1:80/a b",
            "http://localhost:/x",
            "",
            "C:\\nope",
        ] {
            assert!(classify_target(bad, &fs).is_err(), "{bad} must be refused");
        }
    }
}
