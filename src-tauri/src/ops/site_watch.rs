//! Restarts site processes when their files change, so a queue worker stops running the code it
//! loaded before you edited a job. Each process can list glob patterns (`restart_on`, relative to
//! the site folder). A thread of its own scans those files every few seconds; once they have been
//! quiet for a moment after a change, the process is restarted.
//!
//! The matching, the scan and the debounce are separate so the first two are unit-tested on
//! plain data; only [`check`] touches the supervisor.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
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
/// Files and folders looked at per scan. Only folders a pattern can reach are opened, so this is
/// met only by a pattern such as `**/*.php` on a huge site.
const MAX_ENTRIES: usize = 100_000;
/// Folders never scanned, wherever they are: dependencies and version control.
const SKIP_ANYWHERE: &[&str] = &["node_modules", ".git"];
/// Folders never scanned at the top of the site: Composer's packages and Laravel's caches and logs.
/// Deeper ones are the site's own code (`app/Storage`, `resources/views/vendor`).
const SKIP_AT_TOP: &[&str] = &["vendor", "storage"];

fn is_skipped(name: &str, top: bool) -> bool {
    let has = |list: &[&str]| list.iter().any(|d| d.eq_ignore_ascii_case(name));
    has(SKIP_ANYWHERE) || (top && has(SKIP_AT_TOP))
}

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
        if let Some(d) = p
            .split('/')
            .enumerate()
            .find_map(|(i, d)| is_skipped(d, i == 0).then_some(d))
        {
            return Err(CmdError::invalid(format!("{d} is never watched: {r:?}")));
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

/// A pattern split into lower-case names. `**` matches any number of folders (none included), `*`
/// any run of characters and `?` one character, within one name. Case-insensitive, as Windows file
/// names are.
struct Glob(Vec<String>);

/// How far each part of a [`Glob`] has got after some folder names: `reach[i]` means the names so
/// far used up the first `i` parts. Tracking all positions at once keeps many `**` cheap.
type Reach = Vec<bool>;

impl Glob {
    fn new(pattern: &str) -> Self {
        Self(
            pattern
                .to_lowercase()
                .split('/')
                .map(String::from)
                .collect(),
        )
    }

    fn start(&self) -> Reach {
        let mut r = vec![false; self.0.len() + 1];
        r[0] = true;
        self.close(r)
    }

    /// `**` may match nothing, so whatever reaches it also reaches the part after it.
    fn close(&self, mut r: Reach) -> Reach {
        for (i, part) in self.0.iter().enumerate() {
            if r[i] && part == "**" {
                r[i + 1] = true;
            }
        }
        r
    }

    /// The positions after one more name (lower case).
    fn step(&self, r: &Reach, name: &str) -> Reach {
        let mut next = vec![false; r.len()];
        for (i, part) in self.0.iter().enumerate().filter(|(i, _)| r[*i]) {
            if part == "**" {
                next[i] = true;
            } else if wild(part, name) {
                next[i + 1] = true;
            }
        }
        self.close(next)
    }

    fn matches(&self, r: &Reach) -> bool {
        r[self.0.len()]
    }

    /// Whether something inside a folder at this position could still match.
    fn can_go_on(&self, r: &Reach) -> bool {
        r[..self.0.len()].contains(&true)
    }
}

/// Whether the relative path `path` (with `/`) matches `pattern` (see [`Glob`]).
#[cfg(test)]
fn glob_match(pattern: &str, path: &str) -> bool {
    let g = Glob::new(pattern);
    let end = path
        .to_lowercase()
        .split('/')
        .fold(g.start(), |r, name| g.step(&r, name));
    g.matches(&end)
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

/// Scans `root` for files matching any pattern, opening only folders a pattern can reach. Missing
/// folders give an empty snapshot; `None` when there is too much to look through.
pub fn scan(root: &Path, patterns: &[String]) -> Option<Snapshot> {
    scan_up_to(root, patterns, MAX_ENTRIES)
}

fn scan_up_to(root: &Path, patterns: &[String], max: usize) -> Option<Snapshot> {
    let globs: Vec<Glob> = patterns.iter().map(|p| Glob::new(p)).collect();
    let mut out = Snapshot::new();
    let mut seen = 0usize;
    // (folder, its path from the root with a trailing `/`, how far each pattern has got)
    let mut stack: Vec<(PathBuf, String, Vec<Reach>)> = vec![(
        root.to_path_buf(),
        String::new(),
        globs.iter().map(Glob::start).collect(),
    )];
    while let Some((dir, rel_dir, reach)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > max {
                return None;
            }
            // symlinks are neither file nor folder here: not followed, so a link cannot loop the scan
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_dir() && !kind.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if kind.is_dir() && is_skipped(&name, rel_dir.is_empty()) {
                continue;
            }
            let lower = name.to_lowercase();
            let next: Vec<Reach> = globs
                .iter()
                .zip(&reach)
                .map(|(g, r)| g.step(r, &lower))
                .collect();
            let rel = format!("{rel_dir}{name}");
            if kind.is_dir() {
                if globs.iter().zip(&next).any(|(g, r)| g.can_go_on(r)) {
                    stack.push((entry.path(), format!("{rel}/"), next));
                }
                continue;
            }
            if !globs.iter().zip(&next).any(|(g, r)| g.matches(r)) {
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
    Some(out)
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
    /// The folder and patterns each process was last scanned with.
    targets: HashMap<String, (PathBuf, Vec<String>)>,
    /// Processes already reported as having too much to scan.
    too_big: HashSet<String>,
}

impl Watcher {
    /// Says what `key` is about to be scanned with. Edited patterns see other files, which is not a
    /// change to a file: the next scan is a new baseline.
    pub fn target(&mut self, key: &str, root: &Path, patterns: &[String]) {
        let same = self
            .targets
            .get(key)
            .is_some_and(|(r, p)| r == root && p == patterns);
        if !same {
            self.forget(key);
            self.too_big.remove(key);
            self.targets
                .insert(key.to_string(), (root.to_path_buf(), patterns.to_vec()));
        }
    }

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

/// Starts the watcher on its own thread: a scan can take a while on a big site, and must not hold
/// up the monitor, which notices crashes.
pub fn spawn(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("pilotlight-watch".into())
        .spawn(move || {
            let mut watcher = Watcher::default();
            loop {
                std::thread::sleep(POLL);
                check(&app, &app.state::<AppState>(), &mut watcher);
            }
        });
    if let Err(e) = spawned {
        log::error!("cannot start the file watcher: {e}");
    }
}

/// One scan-and-restart pass over every running process that has `restart_on` patterns. A restart
/// runs on its own thread, so a slow stop does not hold up the other processes.
fn check(app: &AppHandle, state: &AppState, watcher: &mut Watcher) {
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
        *watcher = Watcher::default();
        return;
    }
    let roots: HashMap<String, PathBuf> = crate::ops::sites::found(state)
        .into_iter()
        .map(|s| (s.name, s.path))
        .collect();
    for (site, id, patterns) in watched {
        let key = crate::ops::site_procs::key(&site, &id);
        let running = matches!(state.supervisor.status(&key).state, ServiceState::Running);
        let Some(root) = roots.get(&site).filter(|_| running) else {
            watcher.forget(&key);
            continue;
        };
        watcher.target(&key, root, &patterns);
        let Some(snap) = scan(root, &patterns) else {
            watcher.forget(&key);
            if watcher.too_big.insert(key.clone()) {
                log::warn!(
                    "{key} is not watched: its patterns cover more than {MAX_ENTRIES} files"
                );
            }
            continue;
        };
        if watcher.observe(&key, snap, Instant::now()) {
            restart(app, key);
        }
    }
}

fn restart(app: &AppHandle, key: String) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("pilotlight-restart".into())
        .spawn(move || {
            let state = app.state::<AppState>();
            // stopped by the user since the scan: leave it stopped
            if !matches!(state.supervisor.status(&key).state, ServiceState::Running) {
                return;
            }
            match crate::ops::site_procs::restart(&state, &key) {
                Ok(_) => log::info!("restarted {key} after its files changed"),
                Err(e) => {
                    log::warn!("cannot restart {key} after a change: {e}");
                    let error = format!("Its files changed, but it could not be restarted: {e}");
                    crate::ops::monitor_loop::report_stopped(&app, &state, &[(key, Some(error))]);
                }
            }
        });
    if let Err(e) = spawned {
        log::error!("cannot start a restart thread: {e}");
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
        let s = scan(r, &["app/**/*.php".into(), ".env".into()]).unwrap();
        let keys: Vec<&str> = s.keys().map(String::as_str).collect();
        assert_eq!(keys, vec![".env", "app/Jobs/Mail.php"]);
        assert!(scan(r, &[]).unwrap().is_empty());
        assert!(scan(&r.join("missing"), &[".env".into()])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn only_top_level_vendor_and_storage_are_skipped() {
        let root = tempfile::tempdir().unwrap();
        for f in [
            "vendor/a.php",
            "storage/a.php",
            "app/Storage/a.php",
            "views/vendor/a.php",
            "app/node_modules/a.php",
        ] {
            let p = root.path().join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        let s = scan(root.path(), &["**/*.php".into()]).unwrap();
        let keys: Vec<&str> = s.keys().map(String::as_str).collect();
        assert_eq!(keys, vec!["app/Storage/a.php", "views/vendor/a.php"]);
        for p in ["vendor/x.php", "storage/", "app/node_modules/x.js"] {
            assert!(normalize_patterns(&[p.into()]).is_err(), "{p}");
        }
        assert!(normalize_patterns(&["app/Storage/*.php".into()]).is_ok());
    }

    #[test]
    fn folders_no_pattern_can_reach_are_not_counted() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        std::fs::create_dir_all(r.join("app/Jobs")).unwrap();
        std::fs::create_dir_all(r.join("public/uploads")).unwrap();
        std::fs::write(r.join("app/Jobs/Mail.php"), "x").unwrap();
        for i in 0..50 {
            std::fs::write(r.join(format!("public/uploads/{i}.jpg")), "x").unwrap();
        }
        let s = scan_up_to(r, &["app/**/*.php".into()], 10).expect("uploads are not opened");
        assert_eq!(s.len(), 1);
        assert_eq!(
            scan_up_to(r, &["**/*.php".into()], 10),
            None,
            "too much to look through is said, not hidden"
        );
    }

    #[test]
    fn many_double_stars_stay_quick() {
        let pattern = format!("{}x", "**/a/".repeat(30));
        let path = vec!["a"; 60].join("/");
        let t = Instant::now();
        assert!(!glob_match(&pattern, &path));
        assert!(t.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn editing_the_patterns_is_not_a_change() {
        let mut w = Watcher::default();
        let (t0, root) = (Instant::now(), Path::new("C:/site"));
        let a = ["a.php".to_string()];
        let b = ["b.php".to_string()];
        w.target("k", root, &a);
        w.observe("k", snap(&[("a.php", 1)]), t0);
        w.target("k", root, &b);
        assert!(!w.observe("k", snap(&[("b.php", 1)]), t0 + Duration::from_secs(2)));
        w.target("k", root, &b);
        assert!(!w.observe("k", snap(&[("b.php", 1)]), t0 + Duration::from_secs(6)));
        // a real change is still seen
        w.target("k", root, &b);
        assert!(!w.observe("k", snap(&[("b.php", 2)]), t0 + Duration::from_secs(8)));
        assert!(w.observe("k", snap(&[("b.php", 2)]), t0 + Duration::from_secs(10)));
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
