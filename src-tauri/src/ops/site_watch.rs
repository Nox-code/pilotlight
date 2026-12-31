//! Restarts site processes when their files change, so a queue worker stops running the code it
//! loaded before you edited a job. Each process can list glob patterns (`restart_on`, relative to
//! the site folder). The monitor thread scans those files every few seconds; once they have been
//! quiet for a moment after a change, the process is restarted.
//!
//! The matching, the scan and the debounce are separate so the first two are unit-tested on
//! plain data; only [`check`] touches the supervisor.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

use tauri::{AppHandle, Manager};

use crate::error::{CmdError, CmdResult};
use crate::state::AppState;
use crate::types::ServiceState;

/// How often the watched folders are scanned.
pub const POLL: Duration = Duration::from_secs(2);
/// A change restarts the process once nothing has changed for this long (a save can write several files).
pub const QUIET: Duration = Duration::from_millis(1500);
/// Patterns per process.
pub const MAX_PATTERNS: usize = 8;
/// Files looked at per scan. A bigger tree stops the scan there rather than stalling the monitor.
const MAX_FILES: usize = 20_000;
/// Folders never scanned: dependencies, framework caches and version control.
const SKIP_DIRS: &[&str] = &["vendor", "node_modules", "storage", ".git"];

/// What a scan saw: relative path (with `/`) -> (modified, Unix ms; size in bytes).
pub type Snapshot = BTreeMap<String, (u128, u64)>;

/// Checks and tidies the patterns a user typed (pure). Accepts `\` or `/`, drops blanks and
/// duplicates, and refuses anything that could leave the site folder.
pub fn normalize_patterns(raw: &[String]) -> CmdResult<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for r in raw {
        let p = r.trim().replace('\\', "/");
        let p = p.trim_start_matches("./");
        if p.is_empty() {
            continue;
        }
        if p.len() > 160 || p.chars().any(char::is_control) {
            return Err(CmdError::invalid(format!("pattern too long or odd: {r:?}")));
        }
        if p.starts_with('/') || p.contains(':') {
            return Err(CmdError::invalid(format!(
                "patterns are relative to the site folder: {r:?}"
            )));
        }
        if p.split('/').any(|s| s == "..") {
            return Err(CmdError::invalid(format!(
                "patterns cannot use '..': {r:?}"
            )));
        }
        // `config/` means everything under config
        let p = if p.ends_with('/') {
            format!("{p}**")
        } else {
            p.to_string()
        };
        if !out.contains(&p) {
            out.push(p);
        }
    }
    if out.len() > MAX_PATTERNS {
        return Err(CmdError::invalid(format!(
            "at most {MAX_PATTERNS} patterns per process"
        )));
    }
    Ok(out)
}

/// Whether the relative path `path` (with `/`) matches `pattern`. `**` matches any number of
/// folders (none included), `*` any run of characters and `?` one character, within one name.
/// Case-insensitive, as Windows file names are.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let p = pattern.to_lowercase();
    let s = path.to_lowercase();
    let pat: Vec<&str> = p.split('/').collect();
    let segs: Vec<&str> = s.split('/').collect();
    match_segments(&pat, &segs)
}

fn match_segments(pat: &[&str], segs: &[&str]) -> bool {
    match pat.split_first() {
        None => segs.is_empty(),
        Some((&"**", rest)) => (0..=segs.len()).any(|i| match_segments(rest, &segs[i..])),
        Some((first, rest)) => match segs.split_first() {
            Some((name, segs_rest)) => wild(first, name) && match_segments(rest, segs_rest),
            None => false,
        },
    }
}

/// `*` and `?` within one file or folder name.
fn wild(pat: &str, name: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    // the last `*` seen, and the name position it currently absorbs up to
    let mut star: Option<usize> = None;
    let mut absorbed = 0usize;
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            absorbed = ni;
            pi += 1;
        } else if let Some(sp) = star {
            pi = sp + 1;
            absorbed += 1;
            ni = absorbed;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// Scans `root` for files matching any pattern. Missing folders give an empty snapshot.
pub fn scan(root: &Path, patterns: &[String]) -> Snapshot {
    let mut out = Snapshot::new();
    if patterns.is_empty() {
        return out;
    }
    let mut stack = vec![root.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            // symlinks are neither: they are not followed, so a link cannot loop the scan
            if kind.is_dir() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if !SKIP_DIRS.iter().any(|d| d.eq_ignore_ascii_case(&name)) {
                    stack.push(entry.path());
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            seen += 1;
            if seen > MAX_FILES {
                return out;
            }
            let path = entry.path();
            let Ok(rel) = path.strip_prefix(root) else {
                continue;
            };
            let rel = rel.to_string_lossy().replace('\\', "/");
            if !patterns.iter().any(|p| glob_match(p, &rel)) {
                continue;
            }
            if let Ok(md) = entry.metadata() {
                let ms = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis());
                out.insert(rel, (ms, md.len()));
            }
        }
    }
    out
}

struct Tracked {
    snap: Snapshot,
    /// When the last change was seen; `None` once a restart was asked for (or nothing changed).
    changed_at: Option<Instant>,
}

/// Remembers the last scan of each watched process and decides when to restart it.
#[derive(Default)]
pub struct Watcher {
    tracked: HashMap<String, Tracked>,
}

impl Watcher {
    /// Feeds one scan of the process `key`. True when it should restart now: a change was seen
    /// and then stayed quiet for [`QUIET`]. The first scan only records the baseline.
    pub fn observe(&mut self, key: &str, snap: Snapshot, now: Instant) -> bool {
        let Some(t) = self.tracked.get_mut(key) else {
            self.tracked.insert(
                key.to_string(),
                Tracked {
                    snap,
                    changed_at: None,
                },
            );
            return false;
        };
        if t.snap != snap {
            t.snap = snap;
            t.changed_at = Some(now);
            return false;
        }
        match t.changed_at {
            Some(at) if now.duration_since(at) >= QUIET => {
                t.changed_at = None;
                true
            }
            _ => false,
        }
    }

    /// Drops a process that is no longer running or watched; its next scan is a new baseline.
    pub fn forget(&mut self, key: &str) {
        self.tracked.remove(key);
    }
}

/// One scan-and-restart pass over every running process that has `restart_on` patterns. Called
/// from the monitor thread every [`POLL`]; a restart runs on its own thread, so a slow stop does
/// not hold up the monitor.
pub fn check(app: &AppHandle, state: &AppState, watcher: &mut Watcher) {
    let watched: Vec<(String, String, Vec<String>)> = state.with_cfg(|cfg| {
        cfg.site_procs
            .iter()
            .flat_map(|(site, defs)| {
                defs.iter()
                    .filter(|d| !d.restart_on.is_empty())
                    .map(move |d| (site.clone(), d.id.clone(), d.restart_on.clone()))
            })
            .collect()
    });
    if watched.is_empty() {
        return;
    }
    let roots: HashMap<String, std::path::PathBuf> = crate::ops::sites::found(state)
        .into_iter()
        .map(|s| (s.name, s.path))
        .collect();
    let now = Instant::now();
    for (site, id, patterns) in watched {
        let key = crate::ops::site_procs::key(&site, &id);
        let running = matches!(state.supervisor.status(&key).state, ServiceState::Running);
        let Some(root) = roots.get(&site).filter(|_| running) else {
            watcher.forget(&key);
            continue;
        };
        let snap = scan(root, &patterns);
        if watcher.observe(&key, snap, now) {
            let app = app.clone();
            let k = key.clone();
            let spawned = std::thread::Builder::new()
                .name("pilotlight-restart".into())
                .spawn(move || {
                    let state = app.state::<AppState>();
                    match crate::ops::site_procs::restart(&state, &k) {
                        Ok(_) => log::info!("restarted {k} after its files changed"),
                        Err(e) => log::warn!("cannot restart {k} after a change: {e}"),
                    }
                });
            if let Err(e) = spawned {
                log::error!("cannot start a restart thread: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(entries: &[(&str, u128)]) -> Snapshot {
        entries
            .iter()
            .map(|(p, ms)| ((*p).to_string(), (*ms, 10)))
            .collect()
    }

    #[test]
    fn globs_match_like_the_docs_say() {
        assert!(glob_match(".env", ".env"));
        assert!(!glob_match(".env", "app/.env"));
        assert!(glob_match("app/**/*.php", "app/Jobs/SendMail.php"));
        assert!(
            glob_match("app/**/*.php", "app/x.php"),
            "** can match zero folders"
        );
        assert!(!glob_match("app/**/*.php", "app/Jobs/readme.md"));
        assert!(
            !glob_match("app/*.php", "app/Jobs/x.php"),
            "* stays in one folder"
        );
        assert!(glob_match("config/**", "config/app/cache.php"));
        assert!(glob_match("config?.php", "config1.php"));
        assert!(!glob_match("config?.php", "config12.php"));
        assert!(glob_match("*.blade.php", "home.blade.php"));
        assert!(
            glob_match("APP/**/*.PHP", "app/Jobs/x.php"),
            "case-insensitive"
        );
        assert!(glob_match("a*b*c", "axxbyyc") && !glob_match("a*b*c", "axxbyy"));
    }

    #[test]
    fn patterns_are_tidied_and_checked() {
        let raw = vec![
            " .env ".into(),
            "".into(),
            "app\\**\\*.php".into(),
            "./config/".into(),
            ".env".into(),
        ];
        assert_eq!(
            normalize_patterns(&raw).unwrap(),
            vec![".env", "app/**/*.php", "config/**"]
        );
        assert!(normalize_patterns(&["../secrets".into()]).is_err());
        assert!(normalize_patterns(&["/etc/passwd".into()]).is_err());
        assert!(normalize_patterns(&["C:/x".into()]).is_err());
        assert!(normalize_patterns(&["a\nb".into()]).is_err());
        let many: Vec<String> = (0..9).map(|i| format!("f{i}.php")).collect();
        assert!(normalize_patterns(&many).is_err());
        assert_eq!(normalize_patterns(&[]).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn a_change_restarts_once_after_it_has_been_quiet() {
        let mut w = Watcher::default();
        let t0 = Instant::now();
        assert!(
            !w.observe("site:a:q", snap(&[("app/x.php", 1)]), t0),
            "baseline"
        );
        assert!(
            !w.observe(
                "site:a:q",
                snap(&[("app/x.php", 2)]),
                t0 + Duration::from_secs(2)
            ),
            "change seen"
        );
        assert!(
            !w.observe(
                "site:a:q",
                snap(&[("app/x.php", 2)]),
                t0 + Duration::from_millis(3000)
            ),
            "quiet, but not for QUIET yet"
        );
        assert!(
            w.observe(
                "site:a:q",
                snap(&[("app/x.php", 2)]),
                t0 + Duration::from_millis(3600)
            ),
            "quiet for QUIET: restart"
        );
        assert!(
            !w.observe(
                "site:a:q",
                snap(&[("app/x.php", 2)]),
                t0 + Duration::from_secs(10)
            ),
            "one restart per change"
        );
    }

    #[test]
    fn a_change_that_keeps_coming_postpones_the_restart() {
        let mut w = Watcher::default();
        let t0 = Instant::now();
        w.observe("k", snap(&[("a.php", 1)]), t0);
        assert!(!w.observe("k", snap(&[("a.php", 2)]), t0 + Duration::from_secs(2)));
        assert!(!w.observe("k", snap(&[("a.php", 3)]), t0 + Duration::from_secs(4)));
        assert!(!w.observe("k", snap(&[("a.php", 3)]), t0 + Duration::from_secs(5)));
        assert!(w.observe("k", snap(&[("a.php", 3)]), t0 + Duration::from_millis(5600)));
    }

    #[test]
    fn a_new_or_deleted_file_counts_as_a_change_and_forget_resets() {
        let mut w = Watcher::default();
        let t0 = Instant::now();
        w.observe("k", snap(&[]), t0);
        assert!(!w.observe("k", snap(&[("new.php", 1)]), t0 + Duration::from_secs(2)));
        assert!(w.observe("k", snap(&[("new.php", 1)]), t0 + Duration::from_secs(4)));
        w.forget("k");
        assert!(
            !w.observe("k", snap(&[("other.php", 9)]), t0 + Duration::from_secs(6)),
            "new baseline"
        );
    }

    #[test]
    fn scan_finds_matching_files_and_skips_vendor() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        std::fs::create_dir_all(r.join("app/Jobs")).unwrap();
        std::fs::create_dir_all(r.join("vendor/x")).unwrap();
        std::fs::create_dir_all(r.join("storage")).unwrap();
        std::fs::write(r.join("app/Jobs/Mail.php"), "<?php").unwrap();
        std::fs::write(r.join("app/readme.md"), "x").unwrap();
        std::fs::write(r.join("vendor/x/a.php"), "<?php").unwrap();
        std::fs::write(r.join("storage/log.php"), "x").unwrap();
        std::fs::write(r.join(".env"), "A=1").unwrap();
        let s = scan(r, &["app/**/*.php".into(), ".env".into()]);
        let keys: Vec<&str> = s.keys().map(String::as_str).collect();
        assert_eq!(keys, vec![".env", "app/Jobs/Mail.php"]);
        assert!(scan(r, &[]).is_empty());
        assert!(scan(&r.join("missing"), &[".env".into()]).is_empty());
    }

    #[test]
    fn a_rewritten_file_changes_the_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let f = root.path().join(".env");
        std::fs::write(&f, "A=1").unwrap();
        let before = scan(root.path(), &[".env".into()]);
        std::fs::write(&f, "A=12345").unwrap();
        let after = scan(root.path(), &[".env".into()]);
        assert_ne!(
            before, after,
            "size differs even if the clock does not move"
        );
    }
}
