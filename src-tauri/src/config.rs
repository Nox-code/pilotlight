//! Pilotlight home resolution (done in step 1) and pilotlight.json load/save (step 2a).
//!
//! PORTABLE layout: all state lives in PILOTLIGHT_HOME, the folder holding pilotlight.exe, unless the
//! `PILOTLIGHT_HOME` env var overrides it or the folder is not writable (then `%LOCALAPPDATA%\Pilotlight`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use ts_rs::TS;

use serde::{Deserialize, Serialize};

use crate::error::CmdError;
use crate::types::{AppConfig, Mode};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub home: PathBuf,
    pub home_fallback: bool,
    pub config_file: PathBuf,
    pub services: PathBuf,
    pub scripts: PathBuf,
    pub actions: PathBuf,
    pub templates: PathBuf,
    pub backups: PathBuf,
    pub logs: PathBuf,
    pub webview: PathBuf,
    /// The user's theme files (`*.json`, see `themes`).
    pub themes: PathBuf,
}

impl AppPaths {
    pub fn from_home(home: PathBuf, home_fallback: bool) -> Self {
        Self {
            config_file: home.join("pilotlight.json"),
            services: home.join("services"),
            scripts: home.join("scripts"),
            actions: home.join("actions"),
            templates: home.join("templates"),
            backups: home.join("backups"),
            logs: home.join("logs"),
            webview: home.join("webview"),
            themes: home.join("themes"),
            home,
            home_fallback,
        }
    }

    /// Resolves PILOTLIGHT_HOME from the real environment (see module docs) and creates the home
    /// and webview directories.
    pub fn resolve() -> Self {
        let env_home = std::env::var_os("PILOTLIGHT_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let local = std::env::var_os("LOCALAPPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let paths = Self::resolve_with(env_home, exe_dir, local);
        let _ = std::fs::create_dir_all(&paths.webview);
        paths
    }

    /// Pure-ish core of [`resolve`](Self::resolve): picks the first writable candidate.
    pub fn resolve_with(
        env_home: Option<PathBuf>,
        exe_dir: Option<PathBuf>,
        local_app_data: Option<PathBuf>,
    ) -> Self {
        for candidate in env_home.into_iter().chain(exe_dir) {
            if is_writable_dir(&candidate) {
                return Self::from_home(candidate, false);
            }
        }
        let fallback = local_app_data
            .unwrap_or_else(std::env::temp_dir)
            .join("Pilotlight");
        let _ = std::fs::create_dir_all(&fallback);
        Self::from_home(fallback, true)
    }
}

/// The Laragon location probed on first run.
pub const FIRST_RUN_ROOT: &str = "C:\\laragon";

/// Persisted `pilotlight.json`. (`types::AppConfig` is the wire DTO built from this.)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PilotlightJson {
    /// Empty string = not configured yet.
    #[serde(default)]
    pub root: String,
    /// Service/php name -> chosen version folder.
    #[serde(default)]
    pub versions: BTreeMap<String, String>,
    /// App behaviour and look (Settings page).
    #[serde(default)]
    pub prefs: Prefs,
    /// Site name -> PHP folder for sites pinned to a PHP version other than the stack's.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sites_php: BTreeMap<String, String>,
    /// Site name -> its long-running processes (Vite, queue worker...).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub site_procs: BTreeMap<String, Vec<SiteProcDef>>,
    /// Built-in actions the user hid.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_actions: Vec<String>,
    /// Commands and actions Pilotlight runs on a schedule (see `schedule`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedules: Vec<crate::schedule::ScheduleDef>,
    /// Saved stack setups the user switches between (see `ops::profiles`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<Profile>,
}

/// A saved stack setup: versions, web server, and what to start after switching to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// `php`, `node` and service names -> version folder.
    #[serde(default)]
    pub versions: BTreeMap<String, String>,
    /// `apache` or `nginx`.
    #[ts(type = "\"apache\" | \"nginx\"")]
    pub web_server: String,
    /// Services and site processes (`site:<site>:<id>`) started after the switch.
    #[serde(default)]
    pub start: Vec<String>,
}

/// One site process as saved in pilotlight.json.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteProcDef {
    pub id: String,
    pub label: String,
    /// One command line, run with `cmd /d /s /c` in the site folder.
    pub command: String,
    /// Started by "Start all" too.
    #[serde(default)]
    pub with_start_all: bool,
    /// Glob patterns relative to the site folder; a change to a matching file restarts this
    /// process (see `ops::site_watch`). Empty = never.
    #[serde(default)]
    pub restart_on: Vec<String>,
}

/// User preferences persisted under `prefs` in pilotlight.json. Missing fields take the defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
pub struct Prefs {
    /// The window close button hides Pilotlight to the tray (true) or quits it (false).
    pub close_to_tray: bool,
    /// On quit, also kill orphan stack processes under the root (like Nuke, PATH untouched).
    /// Services Pilotlight started always stop with it.
    pub kill_stack_on_quit: bool,
    /// A theme id (see `themes`); unknown ids fall back to the default.
    pub theme: String,
    /// The one-time "still running in the tray" notification has been shown. Set by the
    /// backend only; `set_prefs` keeps the stored value.
    pub tray_hint_shown: bool,
    /// Sites are `http://<folder>.<sites_tld>`.
    pub sites_tld: String,
    /// Folder whose subfolders are sites; empty = `{root}\www`.
    pub sites_dir: String,
    /// "Open terminal" program: one of `ops::sites::TERMINALS`.
    #[ts(type = "\"powershell\" | \"pwsh\" | \"cmd\"")]
    pub terminal: String,
    /// Windows notification when a running service crashes while Pilotlight is hidden.
    pub notify_crash: bool,
    /// Start every enabled service when Pilotlight opens.
    pub start_on_launch: bool,
    /// Pilotlight starts (hidden in the tray) when you sign in to Windows (HKCU Run value).
    pub launch_at_login: bool,
    /// Quitting (or a crash) leaves services running; the next Pilotlight adopts them.
    pub keep_services_on_exit: bool,
    /// Sites also answer on https:// with certificates from Pilotlight's local CA.
    pub sites_https: bool,
    /// MySQL login the new site wizard uses to create databases and writes to `.env`.
    pub mysql_user: String,
    /// Password for `mysql_user`; empty = none. Stored in pilotlight.json as plain text.
    pub mysql_password: String,
    /// Which Node Pilotlight's terminals and site processes use: `auto` (PATH/nvm when there is one,
    /// else Pilotlight's own in `bin\nodejs`), `system` (always PATH) or `pilotlight` (always Pilotlight's own).
    #[ts(type = "\"auto\" | \"system\" | \"pilotlight\"")]
    pub node_source: String,
    /// `apache` or `nginx`: which web server serves the sites. Nginx brings the `php-fcgi`
    /// service with it. Changed only through `set_web_server` (it stops, rewrites and restarts);
    /// `set_prefs` keeps the stored value.
    #[ts(type = "\"apache\" | \"nginx\"")]
    pub web_server: String,
    /// How many past notifications (toasts) the UI keeps for its history panel; 0 = none.
    /// The history itself lives in the webview's storage.
    pub notify_history: u32,
    /// Automatic database backups keep this many per database (the newest).
    pub db_backup_keep: u32,
    /// ngrok's authtoken for sharing sites (empty: ngrok's own ngrok.yml). Plain text in
    /// pilotlight.json, like the MySQL password; handed to ngrok in its environment.
    pub ngrok_authtoken: String,
    /// php-cgi processes per PHP version behind Nginx (1-16). Changed only through
    /// `set_php_pool` (it restarts PHP and rewrites Nginx's upstreams); `set_prefs` keeps it.
    pub php_processes: u32,
    /// `PHP_FCGI_MAX_REQUESTS` for those processes: each exits after this many requests and
    /// Pilotlight starts a fresh one (0 = never). Changed only through `set_php_pool`.
    pub php_max_requests: u32,
    /// Look for a newer Pilotlight on GitHub a few seconds after start-up and then daily, and offer it
    /// in a banner. Installing always waits for a click.
    pub check_for_updates: bool,
    /// Lets AI agents on this PC read the setup through `pilotlight.exe mcp` (see `agent`).
    pub agent_access: bool,
}

/// `current` with the fields named in `patch` (a camelCase JSON object) replaced (pure). An unknown
/// field or a value of the wrong type is an error, so a typo can't be saved as "nothing changed".
pub fn merge_prefs(current: &Prefs, patch: &serde_json::Value) -> Result<Prefs, String> {
    let serde_json::Value::Object(changes) = patch else {
        return Err("preferences must be an object of the fields to change".into());
    };
    let mut merged = serde_json::to_value(current).map_err(|e| e.to_string())?;
    let fields = merged
        .as_object_mut()
        .ok_or("preferences did not serialize to an object")?;
    for (key, value) in changes {
        let Some(slot) = fields.get_mut(key) else {
            return Err(format!("unknown preference: {key}"));
        };
        *slot = value.clone();
    }
    serde_json::from_value(merged).map_err(|e| format!("bad preference value: {e}"))
}

/// Puts back the fields `set_prefs` may not change: the backend or a command of their own sets them,
/// because changing one takes more than saving it (pure).
pub fn keep_owned_prefs(current: &Prefs, prefs: &mut Prefs) {
    prefs.tray_hint_shown = current.tray_hint_shown;
    prefs.web_server = current.web_server.clone();
    prefs.php_processes = current.php_processes;
    prefs.php_max_requests = current.php_max_requests;
    prefs.sites_https = current.sites_https;
}

/// Upper bound for [`Prefs::notify_history`].
pub const MAX_NOTIFY_HISTORY: u32 = 5000;
/// Upper bound for [`Prefs::db_backup_keep`].
pub const MAX_DB_BACKUP_KEEP: u32 = 500;

impl Default for Prefs {
    fn default() -> Self {
        Self {
            close_to_tray: true,
            kill_stack_on_quit: false,
            theme: crate::themes::DEFAULT.to_string(),
            tray_hint_shown: false,
            sites_tld: crate::sites::DEFAULT_TLD.to_string(),
            sites_dir: String::new(),
            terminal: "powershell".to_string(),
            notify_crash: true,
            start_on_launch: false,
            launch_at_login: false,
            keep_services_on_exit: false,
            sites_https: false,
            mysql_user: "root".to_string(),
            mysql_password: String::new(),
            node_source: "auto".to_string(),
            web_server: "apache".to_string(),
            notify_history: 200,
            db_backup_keep: 5,
            ngrok_authtoken: String::new(),
            php_processes: crate::services::php_pool::DEFAULT_PROCESSES,
            php_max_requests: 0,
            check_for_updates: true,
            agent_access: false,
        }
    }
}

impl PilotlightJson {
    pub fn root_path(&self) -> PathBuf {
        PathBuf::from(&self.root)
    }
}

/// First-run default: `candidate` if `candidate\bin` exists, else nothing.
pub fn first_run_root(candidate: &Path) -> Option<String> {
    candidate
        .join("bin")
        .is_dir()
        .then(|| candidate.to_string_lossy().into_owned())
}

/// Parses pilotlight.json text.
pub fn parse(text: &str) -> Result<PilotlightJson, CmdError> {
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| CmdError::invalid(format!("pilotlight.json is not valid: {e}")))
}

/// Loads pilotlight.json. A missing file gives the first-run default (`first_run` is the Laragon
/// candidate, normally [`FIRST_RUN_ROOT`]); a corrupt file is an error.
pub fn load_from(config_file: &Path, first_run: &Path) -> Result<PilotlightJson, CmdError> {
    match std::fs::read_to_string(config_file) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(PilotlightJson {
            root: first_run_root(first_run).unwrap_or_default(),
            versions: BTreeMap::new(),
            prefs: Default::default(),
            sites_php: Default::default(),
            site_procs: Default::default(),
            hidden_actions: Default::default(),
            schedules: Default::default(),
            profiles: Default::default(),
        }),
        Err(e) => Err(e.into()),
    }
}

/// Like [`load_from`], but a config that exists and cannot be read or parsed is moved aside to
/// `<file>.corrupt-<unix ms>` (so the next save cannot silently destroy it) and defaults are used.
pub fn load_or_quarantine(config_file: &Path, first_run: &Path) -> PilotlightJson {
    match load_from(config_file, first_run) {
        Ok(cfg) => cfg,
        Err(e) => {
            let mut aside = config_file.as_os_str().to_owned();
            aside.push(format!(".corrupt-{}", crate::util::fs::now_ms()));
            match std::fs::rename(config_file, &aside) {
                Ok(()) => log::warn!(
                    "{e}; moved it to {}; starting with an empty configuration",
                    Path::new(&aside).display()
                ),
                Err(re) => log::error!(
                    "{e}; could not move it aside ({re}); starting with an empty configuration"
                ),
            }
            PilotlightJson::default()
        }
    }
}

pub fn load(paths: &AppPaths) -> Result<PilotlightJson, CmdError> {
    load_from(&paths.config_file, Path::new(FIRST_RUN_ROOT))
}

pub fn save(paths: &AppPaths, cfg: &PilotlightJson) -> std::io::Result<()> {
    save_to(&paths.config_file, cfg)
}

pub fn save_to(config_file: &Path, cfg: &PilotlightJson) -> std::io::Result<()> {
    let mut text = serde_json::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    text.push('\n');
    if let Some(dir) = config_file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::util::fs::write_atomic(config_file, text.as_bytes())
}

/// A root is usable when `{root}\bin` exists.
pub fn validate_root(root: &Path) -> bool {
    !root.as_os_str().is_empty() && root.join("bin").is_dir()
}

/// `laragon` when `{root}\usr\laragon.ini` exists, otherwise `standalone`. Computed on every load.
pub fn detect_mode(root: &Path) -> Mode {
    if !root.as_os_str().is_empty() && root.join("usr").join("laragon.ini").is_file() {
        Mode::Laragon
    } else {
        Mode::Standalone
    }
}

/// Builds the wire DTO.
pub fn to_wire(paths: &AppPaths, cfg: &PilotlightJson) -> AppConfig {
    let root = cfg.root_path();
    let s = |p: &Path| p.to_string_lossy().into_owned();
    AppConfig {
        root: cfg.root.clone(),
        root_valid: validate_root(&root),
        mode: detect_mode(&root),
        versions: cfg
            .versions
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        home: s(&paths.home),
        home_fallback: paths.home_fallback,
        exe: std::env::current_exe().map_or_else(|_| "pilotlight.exe".into(), |p| s(&p)),
        services_dir: s(&paths.services),
        scripts_dir: s(&paths.scripts),
        actions_dir: s(&paths.actions),
        logs_dir: s(&paths.logs),
        backups_dir: s(&paths.backups),
        prefs: cfg.prefs.clone(),
    }
}

/// Creates the directory if needed and proves it is writable with a probe file.
fn is_writable_dir(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".pilotlight-write-probe-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_prefs_changes_only_the_named_fields() {
        let current = Prefs {
            mysql_password: "set-by-reset".into(),
            db_backup_keep: 9,
            ..Prefs::default()
        };
        let merged = merge_prefs(&current, &serde_json::json!({ "theme": "nord" })).unwrap();
        assert_eq!(merged.theme, "nord");
        // a page holding an older copy no longer sends these, so they survive
        assert_eq!(merged.mysql_password, "set-by-reset");
        assert_eq!(merged.db_backup_keep, 9);
    }

    #[test]
    fn merge_prefs_refuses_unknown_fields_wrong_types_and_non_objects() {
        let p = Prefs::default();
        assert!(merge_prefs(&p, &serde_json::json!({ "themee": "nord" }))
            .unwrap_err()
            .contains("unknown preference: themee"));
        assert!(merge_prefs(&p, &serde_json::json!({ "dbBackupKeep": "five" })).is_err());
        assert!(merge_prefs(&p, &serde_json::json!(["theme"])).is_err());
        assert_eq!(merge_prefs(&p, &serde_json::json!({})).unwrap(), p);
    }

    /// Every preference is either the Settings page's to change or owned by a command. A new field
    /// fails here until it is put in one of the lists (and in `keep_owned_prefs` if it's owned).
    #[test]
    fn set_prefs_changes_only_the_fields_no_command_owns() {
        const OWNED: &[&str] = &[
            "trayHintShown",
            "webServer",
            "phpProcesses",
            "phpMaxRequests",
            "sitesHttps",
        ];
        const EDITABLE: &[&str] = &[
            "closeToTray",
            "killStackOnQuit",
            "theme",
            "sitesTld",
            "sitesDir",
            "terminal",
            "notifyCrash",
            "startOnLaunch",
            "launchAtLogin",
            "keepServicesOnExit",
            // also set by the root password reset, which must stay possible to edit afterwards
            "mysqlUser",
            "mysqlPassword",
            "nodeSource",
            "notifyHistory",
            "dbBackupKeep",
            "ngrokAuthtoken",
            "checkForUpdates",
            "agentAccess",
        ];
        let current = Prefs::default();
        let before = serde_json::to_value(&current).unwrap();
        for (key, value) in before.as_object().unwrap() {
            let owned = OWNED.contains(&key.as_str());
            assert!(
                owned != EDITABLE.contains(&key.as_str()),
                "{key} must be in exactly one of OWNED and EDITABLE"
            );
            let other = match value {
                serde_json::Value::Bool(b) => serde_json::json!(!b),
                serde_json::Value::Number(n) => serde_json::json!(n.as_u64().unwrap() + 1),
                serde_json::Value::String(s) => serde_json::json!(format!("{s}x")),
                _ => panic!("{key}: teach this test how to change {value}"),
            };
            let mut prefs =
                merge_prefs(&current, &serde_json::json!({ key.as_str(): other })).unwrap();
            assert_ne!(prefs, current, "{key}: the patch changed nothing");
            keep_owned_prefs(&current, &mut prefs);
            let after = serde_json::to_value(&prefs).unwrap();
            assert_eq!(
                after[key.as_str()],
                if owned { value.clone() } else { other },
                "{key}"
            );
        }
    }

    #[test]
    fn corrupt_config_is_moved_aside_and_defaults_used() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("pilotlight.json");
        std::fs::write(&f, "{ not json").unwrap();
        let cfg = load_or_quarantine(&f, &dir.path().join("no-laragon"));
        assert_eq!(cfg, PilotlightJson::default());
        assert!(!f.exists());
        let moved: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(moved.len(), 1);
        assert!(
            moved[0].starts_with("pilotlight.json.corrupt-"),
            "{moved:?}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join(&moved[0])).unwrap(),
            "{ not json"
        );
    }

    #[test]
    fn env_home_wins() {
        let env = tempfile::tempdir().unwrap();
        let exe = tempfile::tempdir().unwrap();
        let p = AppPaths::resolve_with(
            Some(env.path().to_path_buf()),
            Some(exe.path().to_path_buf()),
            None,
        );
        assert_eq!(p.home, env.path());
        assert!(!p.home_fallback);
        assert_eq!(p.config_file, env.path().join("pilotlight.json"));
        assert_eq!(p.webview, env.path().join("webview"));
    }

    #[test]
    fn exe_dir_used_without_env() {
        let exe = tempfile::tempdir().unwrap();
        let p = AppPaths::resolve_with(None, Some(exe.path().to_path_buf()), None);
        assert_eq!(p.home, exe.path());
        assert!(!p.home_fallback);
    }

    #[test]
    fn first_run_defaults_to_candidate_with_bin() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_file = dir.path().join("pilotlight.json");
        let candidate = dir.path().join("laragon");
        // no candidate: root unset
        let c = load_from(&cfg_file, &candidate).unwrap();
        assert_eq!(c.root, "");
        std::fs::create_dir_all(candidate.join("bin")).unwrap();
        let c = load_from(&cfg_file, &candidate).unwrap();
        assert_eq!(c.root, candidate.to_string_lossy());
        assert!(c.versions.is_empty());
    }

    #[test]
    fn save_then_load_round_trips_and_existing_file_wins() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_file = dir.path().join("sub").join("pilotlight.json");
        let mut c = PilotlightJson {
            root: "C:\\pilotlight".into(),
            versions: BTreeMap::new(),
            prefs: Default::default(),
            sites_php: Default::default(),
            site_procs: Default::default(),
            hidden_actions: Default::default(),
            schedules: Default::default(),
            profiles: Default::default(),
        };
        c.versions.insert("php".into(), "php-8.4.8".into());
        save_to(&cfg_file, &c).unwrap();
        let again = load_from(&cfg_file, dir.path()).unwrap();
        assert_eq!(again, c);
        let text = std::fs::read_to_string(&cfg_file).unwrap();
        assert!(text.contains("\"versions\""));
    }

    #[test]
    fn prefs_default_when_missing_and_partial() {
        let c = parse("{\"root\":\"C:/x\"}").unwrap();
        assert_eq!(c.prefs, Prefs::default());
        assert!(c.prefs.close_to_tray && !c.prefs.kill_stack_on_quit);
        let c = parse("{\"prefs\":{\"closeToTray\":false}}").unwrap();
        assert!(!c.prefs.close_to_tray);
        assert_eq!(c.prefs.theme, "soot");
    }

    #[test]
    fn parse_tolerates_missing_fields_and_rejects_garbage() {
        assert_eq!(parse("{}").unwrap(), PilotlightJson::default());
        assert_eq!(
            parse("\u{feff}{\"root\":\"C:\\\\x\"}").unwrap().root,
            "C:\\x"
        );
        assert!(matches!(parse("{nope"), Err(CmdError::Invalid(_))));
    }

    #[test]
    fn mode_is_detected_from_laragon_ini() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(detect_mode(dir.path()), Mode::Standalone);
        std::fs::create_dir_all(dir.path().join("bin").join("php").join("php-8.3.1")).unwrap();
        assert_eq!(detect_mode(dir.path()), Mode::Standalone);
        assert!(validate_root(dir.path()));
        std::fs::create_dir_all(dir.path().join("usr")).unwrap();
        std::fs::write(dir.path().join("usr").join("laragon.ini"), "[php]\r\n").unwrap();
        assert_eq!(detect_mode(dir.path()), Mode::Laragon);
        assert_eq!(detect_mode(Path::new("")), Mode::Standalone);
        assert!(!validate_root(Path::new("")));
    }

    #[test]
    fn unwritable_exe_dir_falls_back_to_local_app_data() {
        let local = tempfile::tempdir().unwrap();
        let file = tempfile::NamedTempFile::new().unwrap(); // a file, so create_dir_all under it fails
        let bad = file.path().join("sub");
        let p = AppPaths::resolve_with(None, Some(bad), Some(local.path().to_path_buf()));
        assert!(p.home_fallback);
        assert_eq!(p.home, local.path().join("Pilotlight"));
    }
}
