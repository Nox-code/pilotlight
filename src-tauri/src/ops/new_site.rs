//! New site wizard: a blank PHP site, Laravel (`composer create-project laravel/laravel`) or a
//! Laravel starter kit (React, Vue, Livewire) with SQLite, MySQL or PostgreSQL; WordPress (the
//! latest zip from wordpress.org, SHA-1 checked, plus a MySQL database and `wp-config.php`);
//! Symfony's skeleton; or `composer create-project` of any package the user names.
//!
//! Every option is checked before it is offered ([`preflight`]): the PHP version and the
//! extensions Composer and Laravel need (with a one-click fix when the DLL is there), Composer,
//! Node for the starter kits, the database server (and its PDO driver) the site will use, and
//! whether Packagist is reachable. [`create`] runs the same checks again and refuses what would not work.
//!
//! The Laravel installer is not needed: the starter kits are Composer packages too, which is
//! what `laravel new` uses under the hood.

use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::error::{CmdError, CmdResult};
use crate::ops::{mysql, sites as site_ops, win_path};
use crate::state::AppState;
use crate::types::{
    DbServerState, NewSiteCheck, NewSiteEnv, NewSiteFix, NewSiteProgress, NewSiteReport,
    NewSiteRequest,
};
use crate::util::stream;
use crate::util::win::CREATE_NO_WINDOW;
use crate::{php, sites};

/// Composer or npm on a slow connection.
const STEP_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Laravel 12 and the starter kits need PHP 8.2.
const MIN_PHP: [u64; 2] = [8, 2];
/// Vite 7 needs Node 20.19 (or 22.12).
const MIN_NODE: [u64; 2] = [20, 19];

/// Where a template's files come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A folder with `public\index.php`.
    Blank,
    /// `composer create-project <package>`.
    Composer(&'static str),
    /// `composer create-project` with the package the user typed.
    AnyComposer,
    /// The latest release zip from wordpress.org.
    WordPress,
}

/// (template id, label, source).
pub const TEMPLATES: &[(&str, &str, Source)] = &[
    ("blank", "Blank PHP", Source::Blank),
    ("laravel", "Laravel", Source::Composer("laravel/laravel")),
    (
        "react",
        "Laravel + React",
        Source::Composer("laravel/react-starter-kit"),
    ),
    (
        "vue",
        "Laravel + Vue",
        Source::Composer("laravel/vue-starter-kit"),
    ),
    (
        "livewire",
        "Laravel + Livewire",
        Source::Composer("laravel/livewire-starter-kit"),
    ),
    ("wordpress", "WordPress", Source::WordPress),
    ("symfony", "Symfony", Source::Composer("symfony/skeleton")),
    ("composer", "Composer package", Source::AnyComposer),
];

/// Laravel and its starter kits: these get a database, APP_URL and Mailpit in `.env`.
pub fn is_laravel(template: &str) -> bool {
    ["laravel", "react", "vue", "livewire"].contains(&template)
}

/// WordPress 6.6+ needs PHP 7.4 (`php_version` in wordpress.org's version check).
const MIN_PHP_WORDPRESS: [u64; 2] = [7, 4];

/// Extensions Composer and Laravel cannot do without (as `php -m` names them, lowercased).
const REQUIRED_EXT: &[&str] = &[
    "openssl",
    "mbstring",
    "fileinfo",
    "curl",
    "tokenizer",
    "ctype",
    "dom",
    "xml",
    "pdo",
    "filter",
];

static RUNNING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);

fn check(
    id: &str,
    label: &str,
    level: &str,
    detail: impl Into<String>,
    gates: &[&str],
) -> NewSiteCheck {
    NewSiteCheck {
        id: id.into(),
        label: label.into(),
        level: level.into(),
        detail: detail.into(),
        gates: gates.iter().map(|g| g.to_string()).collect(),
        fix: None,
    }
}

/// The gates an option depends on (pure). `php`: a working PHP; `php82`: 8.2 or newer (Laravel
/// 12, Symfony 7); `composer`: Composer and the extensions it needs; `wp`: what WordPress needs
/// from PHP; `wpdb`: the MySQL server for WordPress (kept apart so the WordPress card stays
/// pickable while MySQL needs a login, and its fix can show). A starter kit needs everything
/// Laravel needs, plus Node. Mirrored in `NewSiteDialog.svelte`.
pub fn gates_for(template: &str, database: &str, assets: bool) -> Vec<&'static str> {
    let mut g = vec!["all"];
    match template {
        "blank" => {}
        "wordpress" => g.extend(["php", "wp", "wpdb"]),
        "symfony" => g.extend(["php", "php82", "composer"]),
        "composer" => g.extend(["php", "composer"]),
        _ => {
            g.extend(["php", "php82", "composer"]);
            g.push(match database {
                "mysql" => "mysql",
                "pgsql" => "pgsql",
                _ => "sqlite",
            });
            if template != "laravel" {
                g.push("kit");
            }
            if assets || template != "laravel" {
                g.push("assets");
            }
        }
    }
    g
}

/// `vendor/package` or `vendor/package:constraint` -> (package, constraint) (pure). Composer's
/// own name rules; the constraint may not start with `-` (it is passed as an argument).
pub fn parse_package(text: &str) -> Result<(String, Option<String>), String> {
    let text = text.trim();
    let (name, version) = match text.split_once(':') {
        Some((n, v)) => (n.trim(), Some(v.trim())),
        None => (text, None),
    };
    let part_ok = |p: &str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
            && p.starts_with(|c: char| c.is_ascii_alphanumeric())
            && p.ends_with(|c: char| c.is_ascii_alphanumeric())
    };
    match name.split_once('/') {
        Some((v, p)) if part_ok(v) && part_ok(p) => {}
        _ => {
            return Err(
                "type a Composer package as vendor/name, e.g. cakephp/app (lowercase)".into(),
            )
        }
    }
    let version = match version {
        None => None,
        Some(v)
            if !v.is_empty()
                && !v.starts_with('-')
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || " .*^~<>=|,@-_".contains(c)) =>
        {
            Some(v.to_string())
        }
        Some(_) => return Err("the version after : is not a Composer constraint".into()),
    };
    Ok((name.to_string(), version))
}

/// The failing checks that stand in the way of these options (pure).
pub fn blockers<'a>(
    checks: &'a [NewSiteCheck],
    template: &str,
    database: &str,
    assets: bool,
) -> Vec<&'a NewSiteCheck> {
    let gates = gates_for(template, database, assets);
    checks
        .iter()
        .filter(|c| c.level == "fail" && c.gates.iter().any(|g| gates.contains(&g.as_str())))
        .collect()
}

/// Validates a new site name (pure): already a clean hostname label, not a Windows device name.
pub fn validate_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("type a name".into());
    }
    if sites::site_name(name).as_deref() != Some(name) {
        return Err("use lowercase letters, digits and hyphens (not at the start or end)".into());
    }
    const DEVICES: &[&str] = &["con", "prn", "aux", "nul"];
    let device = DEVICES.contains(&name)
        || ((name.starts_with("com") || name.starts_with("lpt"))
            && name.len() == 4
            && name.as_bytes()[3].is_ascii_digit());
    if device {
        return Err(format!("{name} is reserved by Windows"));
    }
    Ok(())
}

/// The name check shown under the name field: valid, and no folder or site already has it.
pub fn check_name(state: &AppState, name: &str) -> NewSiteCheck {
    let name = name.trim();
    if let Err(e) = validate_name(name) {
        return check("name", "Name", "fail", e, &["all"]);
    }
    let dir = site_ops::sites_dir(state);
    // symlink_metadata: a link whose target is gone still takes the name
    if std::fs::symlink_metadata(dir.join(name)).is_ok() {
        return check(
            "name",
            "Name",
            "fail",
            format!("{} already exists", win_path(&dir.join(name))),
            &["all"],
        );
    }
    if let Some(f) = site_ops::found(state).into_iter().find(|f| f.name == name) {
        return check(
            "name",
            "Name",
            "fail",
            format!(
                "the folder {} is already served as {}",
                win_path(&f.path),
                f.domain
            ),
            &["all"],
        );
    }
    let tld = site_ops::tld(state);
    check(
        "name",
        "Name",
        "ok",
        format!("{}://{name}.{tld}", site_ops::scheme(state)),
        &["all"],
    )
}

/// Runs a short command and returns (success, stdout + stderr), or `None` if it did not start
/// or ran past `timeout` (it is killed).
pub(crate) fn capture(cmd: &mut Command, timeout: Duration) -> Option<(bool, String)> {
    capture_split(cmd, timeout).map(|(ok, mut out, err)| {
        out.push_str(&err);
        (ok, out)
    })
}

/// [`capture`] with stdout and stderr kept apart: (success, stdout, stderr).
pub(crate) fn capture_split(
    cmd: &mut Command,
    timeout: Duration,
) -> Option<(bool, String, String)> {
    capture_split_input(cmd, Stdio::null(), timeout)
}

/// [`capture_split`] with `stdin` as the child's input (a file to feed `mysql.exe`).
pub(crate) fn capture_split_input(
    cmd: &mut Command,
    stdin: Stdio,
    timeout: Duration,
) -> Option<(bool, String, String)> {
    cmd.stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW);
    let (mut child, job) = crate::services::job::spawn_in_job(cmd).ok()?;
    let (mut out, mut err) = (child.stdout.take()?, child.stderr.take()?);
    let r = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = std::io::Read::read_to_end(&mut out, &mut s);
        s
    });
    let e = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = std::io::Read::read_to_end(&mut err, &mut s);
        s
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if started.elapsed() > timeout => break None,
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => break None,
        }
    };
    job.terminate();
    let out = String::from_utf8_lossy(&r.join().unwrap_or_default()).into_owned();
    let err = String::from_utf8_lossy(&e.join().unwrap_or_default()).into_owned();
    status.map(|s| (s.success(), out, err))
}

/// Loaded PHP modules from `php -m`, lowercased.
pub fn php_modules(php_exe: &Path) -> Option<Vec<String>> {
    let (ok, text) = capture(Command::new(php_exe).arg("-m"), Duration::from_secs(10))?;
    ok.then(|| {
        text.lines()
            .map(|l| l.trim().to_ascii_lowercase())
            .filter(|l| !l.is_empty() && !l.starts_with('['))
            .collect()
    })
}

/// `composer.phar`: Laragon's, else the first one on PATH (next to a composer.bat).
fn find_composer(state: &AppState, path_var: &str) -> Option<PathBuf> {
    let laragon = state
        .root()
        .join("bin")
        .join("composer")
        .join("composer.phar");
    if laragon.is_file() {
        return Some(laragon);
    }
    std::env::split_paths(path_var)
        .map(|d| d.join("composer.phar"))
        .find(|p| p.is_file())
}

fn find_in(path_var: &str, exe: &str) -> Option<PathBuf> {
    std::env::split_paths(path_var)
        .map(|d| d.join(exe))
        .find(|p| p.is_file())
}

/// `v20.19.1` -> [20, 19, 1] (pure).
pub fn node_version(text: &str) -> Option<Vec<u64>> {
    let v = text.trim().strip_prefix('v').unwrap_or(text.trim());
    let parts: Vec<u64> = v.split('.').map_while(|p| p.parse().ok()).collect();
    (!parts.is_empty()).then_some(parts)
}

fn packagist_reachable() -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    ("repo.packagist.org", 443)
        .to_socket_addrs()
        .ok()
        .and_then(|mut a| a.next())
        .is_some_and(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(3)).is_ok())
}

/// Everything the wizard needs to know before offering its options.
pub fn preflight(state: &AppState) -> NewSiteEnv {
    let dir = site_ops::sites_dir(state);
    let (path_var, _) = site_ops::stack_path(state, &dir);
    let mut checks = Vec::new();

    if !dir.is_dir() {
        checks.push(check(
            "dir",
            "Sites folder",
            "fail",
            format!(
                "{} does not exist; create it or pick another in Settings",
                win_path(&dir)
            ),
            &["all"],
        ));
    }

    // PHP and its extensions
    let folder = state.cfg().versions.get("php").cloned();
    let php_dir = folder
        .as_ref()
        .map(|f| php::discover::php_root(&state.root()).join(f));
    let php_exe = php_dir
        .as_ref()
        .map(|d| d.join("php.exe"))
        .filter(|p| p.is_file());
    let php_version = folder.as_deref().map(php::discover::parse_version);
    match (&php_exe, &php_version) {
        (Some(_), Some(v)) => {
            let key = php::discover::version_key(v);
            if key.as_slice() >= MIN_PHP.as_slice() {
                checks.push(check("php", "PHP", "ok", format!("PHP {v}"), &["php"]));
            } else if key.as_slice() >= MIN_PHP_WORDPRESS.as_slice() {
                checks.push(check("php", "PHP", "fail", format!("PHP {v} is too old for Laravel 12 and Symfony 7; switch to 8.2 or newer on the PHP page"), &["php82"]));
            } else {
                checks.push(check("php", "PHP", "fail", format!("PHP {v} is too old for WordPress, Laravel and Symfony; switch to 8.2 or newer on the PHP page"), &["php82", "wp"]));
            }
        }
        _ => checks.push(check(
            "php",
            "PHP",
            "fail",
            "no PHP version is selected; pick one on the PHP page",
            &["php"],
        )),
    }
    if let (Some(exe), Some(dir), Some(folder)) = (&php_exe, &php_dir, &folder) {
        if !php::ini::ini_path(dir).is_file() {
            let mut c = check("php.ini", "php.ini", "fail", "this PHP has no php.ini, so it cannot use HTTPS, MySQL or the extensions frameworks need", &["php"]);
            c.fix = Some(NewSiteFix::CreatePhpIni {
                folder: folder.clone(),
            });
            checks.push(c);
        } else {
            match php_modules(exe) {
                None => checks.push(check(
                    "php-run",
                    "PHP",
                    "fail",
                    format!("{} did not run", win_path(exe)),
                    &["php"],
                )),
                Some(mods) => {
                    let have_dll = php::ini::available(&dir.join("ext"));
                    let mut ext = |name: &str, level: &str, why: &str, gates: &[&str]| {
                        if mods.iter().any(|m| m == name) {
                            return;
                        }
                        let mut c = check(
                            &format!("ext:{name}"),
                            &format!("{name} extension"),
                            level,
                            why,
                            gates,
                        );
                        if have_dll.iter().any(|h| h == name) {
                            c.fix = Some(NewSiteFix::EnableExtension {
                                folder: folder.clone(),
                                name: name.to_string(),
                            });
                        } else {
                            c.detail.push_str(&format!(
                                " (ext\\php_{name}.dll is not in this PHP folder)"
                            ));
                        }
                        checks.push(c);
                    };
                    for name in REQUIRED_EXT {
                        ext(
                            name,
                            "fail",
                            "Composer and the frameworks need it",
                            &["composer"],
                        );
                    }
                    ext(
                        "zip",
                        "warn",
                        "without it Composer downloads packages much more slowly",
                        &["composer"],
                    );
                    ext(
                        "pdo_sqlite",
                        "fail",
                        "needed for an SQLite database",
                        &["sqlite"],
                    );
                    ext(
                        "pdo_mysql",
                        "fail",
                        "needed for a MySQL database",
                        &["mysql"],
                    );
                    ext(
                        "pdo_pgsql",
                        "fail",
                        "needed for a PostgreSQL database",
                        &["pgsql"],
                    );
                    ext(
                        "mysqli",
                        "fail",
                        "WordPress talks to MySQL through it",
                        &["wp"],
                    );
                }
            }
        }
    }

    // Composer and Packagist
    match find_composer(state, &path_var) {
        Some(p) => checks.push(check(
            "composer",
            "Composer",
            "ok",
            win_path(&p),
            &["composer"],
        )),
        None => checks.push(check(
            "composer",
            "Composer",
            "fail",
            "composer.phar was not found in bin\\composer or on PATH; install it from Setup",
            &["composer"],
        )),
    }
    if !packagist_reachable() {
        checks.push(check(
            "network",
            "Packagist",
            "warn",
            "repo.packagist.org cannot be reached; only packages in Composer's cache will install",
            &["composer"],
        ));
    }

    // Node, for the starter kits and asset builds
    let node = find_in(&path_var, "node.exe");
    let npm = find_in(&path_var, "npm.cmd");
    match (&node, &npm) {
        (Some(n), Some(_)) => {
            let v = capture(Command::new(n).arg("--version"), Duration::from_secs(10))
                .and_then(|(_, t)| node_version(&t));
            match v {
                Some(v) if v.as_slice() >= MIN_NODE.as_slice() => {
                    let s = v.iter().map(u64::to_string).collect::<Vec<_>>().join(".");
                    checks.push(check(
                        "node",
                        "Node",
                        "ok",
                        format!("Node {s}"),
                        &["kit", "assets"],
                    ));
                }
                Some(v) => {
                    let s = v.iter().map(u64::to_string).collect::<Vec<_>>().join(".");
                    checks.push(check(
                        "node",
                        "Node",
                        "fail",
                        format!("Node {s} is too old for Vite; install 20.19 or newer"),
                        &["kit", "assets"],
                    ));
                }
                None => checks.push(check(
                    "node",
                    "Node",
                    "fail",
                    format!("{} did not report a version", win_path(n)),
                    &["kit", "assets"],
                )),
            }
        }
        _ => checks.push(check(
            "node",
            "Node",
            "fail",
            "Node and npm were not found on PATH; the starter kits need them to build",
            &["kit", "assets"],
        )),
    }

    // MySQL
    let (db, _) = crate::ops::databases::probe(state);
    let mut c = match db.state {
        DbServerState::Ok if db.external => {
            check("mysql", "MySQL", "warn", db.detail, &["mysql", "wpdb"])
        }
        DbServerState::Ok => check(
            "mysql",
            "MySQL",
            "ok",
            format!("{} on port {}", db.user, db.port),
            &["mysql", "wpdb"],
        ),
        _ => check("mysql", "MySQL", "fail", db.detail, &["mysql", "wpdb"]),
    };
    c.fix = match db.state {
        DbServerState::Login => Some(NewSiteFix::MysqlLogin { user: db.user }),
        DbServerState::Stopped => Some(NewSiteFix::StartMysql),
        _ => None,
    };
    checks.push(c);

    // PostgreSQL
    let (pg, _) = crate::ops::databases::probe_pg(state);
    let mut c = match pg.state {
        DbServerState::Ok if pg.external => {
            check("pgsql", "PostgreSQL", "warn", pg.detail, &["pgsql"])
        }
        DbServerState::Ok => check(
            "pgsql",
            "PostgreSQL",
            "ok",
            format!("{} on port {}", pg.user, pg.port),
            &["pgsql"],
        ),
        _ => check("pgsql", "PostgreSQL", "fail", pg.detail, &["pgsql"]),
    };
    if pg.state == DbServerState::Stopped {
        c.fix = Some(NewSiteFix::StartPostgres);
    }
    checks.push(c);

    NewSiteEnv {
        checks,
        php: php_version,
        tld: site_ops::tld(state),
        dir: win_path(&dir),
        scheme: site_ops::scheme(state).to_string(),
    }
}

/// A value for a .env line: bare when that is safe, else single-quoted (literal in phpdotenv),
/// else double-quoted with `\` and `"` escaped. Pure.
pub fn env_quote(v: &str) -> String {
    if v.chars()
        .all(|c| c.is_ascii_alphanumeric() || "_-.@+:/,".contains(c))
    {
        return v.to_string();
    }
    if !v.contains('\'') {
        return format!("'{v}'");
    }
    format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Sets `key=value` in .env text, replacing a commented-out `# key=...` line when there is no
/// live one (Laravel's .env.example ships the MySQL settings commented out). Pure.
pub fn set_env_uncomment(text: &str, key: &str, value: &str) -> String {
    let live = text.lines().any(|l| {
        let t = l.trim_start();
        !t.starts_with('#') && t.split_once('=').is_some_and(|(k, _)| k.trim() == key)
    });
    if live {
        return crate::ops::artisan::set_env_value(text, key, value);
    }
    let mut done = false;
    let out: String = text
        .split_inclusive('\n')
        .map(|l| {
            let body = l.trim_start().strip_prefix('#').map(str::trim_start);
            if !done
                && body
                    .and_then(|b| b.split_once('='))
                    .is_some_and(|(k, _)| k.trim() == key)
            {
                done = true;
                let ending = if l.ends_with("\r\n") {
                    "\r\n"
                } else if l.ends_with('\n') {
                    "\n"
                } else {
                    ""
                };
                format!("{key}={value}{ending}")
            } else {
                l.to_string()
            }
        })
        .collect();
    if done {
        out
    } else {
        crate::ops::artisan::set_env_value(text, key, value)
    }
}

struct Runner<'a> {
    emit: &'a dyn Fn(NewSiteProgress),
    log: Option<std::fs::File>,
    /// Lines starting with this go to the log file only (an older composer.phar on a newer PHP
    /// prints pages of deprecation notices).
    quiet: Option<&'static str>,
}

impl Runner<'_> {
    fn step(&mut self, s: &str) {
        self.line(&format!("==> {s}"));
        (self.emit)(NewSiteProgress {
            step: Some(s.to_string()),
            line: None,
        });
    }

    fn line(&mut self, l: &str) {
        if let Some(f) = self.log.as_mut() {
            let _ = writeln!(f, "{l}");
        }
        if self.quiet.is_some_and(|q| l.starts_with(q)) {
            return;
        }
        (self.emit)(NewSiteProgress {
            step: None,
            line: Some(l.to_string()),
        });
    }

    /// Runs `cmd`, streaming its output. `Ok(false)` when it failed; `Cancelled` when stopped.
    fn run(&mut self, cmd: &mut Command) -> CmdResult<bool> {
        if CANCEL.load(Ordering::SeqCst) {
            return Err(CmdError::Cancelled("the new site was cancelled".into()));
        }
        let program = format!("{:?}", cmd.get_program());
        let outcome = stream::run(cmd, STEP_TIMEOUT, &CANCEL, &mut |l| self.line(&l))
            .map_err(|e| CmdError::Io(format!("cannot start {program}: {e}")))?;
        if outcome.timed_out {
            self.line(&format!(
                "[Pilotlight stopped it after {} minutes]",
                STEP_TIMEOUT.as_secs() / 60
            ));
        }
        if outcome.cancelled {
            return Err(CmdError::Cancelled("the new site was cancelled".into()));
        }
        Ok(outcome.success())
    }
}

/// Stops the running creation (its folder is removed when Composer had not finished).
pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

struct RunningGuard;
impl Drop for RunningGuard {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

const BLANK_INDEX: &str = r#"<?php
// Created by Pilotlight. Replace this file with your site.
?><!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>{domain}</title>
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:40rem;margin:4rem auto;padding:0 1rem;color:#222}code{background:#f2f2f2;padding:.1em .3em}</style>
</head>
<body>
<h1>{domain}</h1>
<p>Running PHP <?= PHP_VERSION ?>. Edit <code>public/index.php</code> to get started.</p>
</body>
</html>
"#;

const WP_VERSION_CHECK: &str = "https://api.wordpress.org/core/version-check/1.7/";

/// The newest WordPress release from wordpress.org's version check: (version, zip URL). Pure.
pub fn parse_wp_offer(json: &str) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let offer = v.get("offers")?.as_array()?.first()?;
    let version = offer.get("version")?.as_str()?.to_string();
    let url = offer
        .get("packages")
        .and_then(|p| p.get("full"))
        .or_else(|| offer.get("download"))?
        .as_str()?
        .to_string();
    (url.starts_with("https://") && url.ends_with(".zip")).then_some((version, url))
}

/// The hex digest at the start of a `.sha1` file, if it is one. Pure.
pub fn parse_sha1(text: &str) -> Option<String> {
    let h = text.split_whitespace().next()?;
    (h.len() == 40 && h.chars().all(|c| c.is_ascii_hexdigit())).then(|| h.to_ascii_lowercase())
}

/// A PHP single-quoted string literal. Pure.
pub fn php_quote(v: &str) -> String {
    format!("'{}'", v.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// 64 random characters for WordPress's keys and salts (no quotes or backslashes).
fn wp_salt() -> CmdResult<String> {
    const SET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789!@#$%^&*()-_[]{}<>~+=,.;:/?|";
    let mut bytes = [0u8; 64];
    getrandom::fill(&mut bytes).map_err(|e| {
        CmdError::Io(format!(
            "Windows gave no random bytes for the WordPress keys: {e}"
        ))
    })?;
    Ok(bytes
        .iter()
        .map(|b| SET[*b as usize % SET.len()] as char)
        .collect())
}

/// `wp-config.php` from WordPress's `wp-config-sample.php` (pure apart from `salt`): the database
/// settings, fresh keys and salts, and `WP_ENVIRONMENT_TYPE` local. Line endings are kept.
pub fn wp_config(
    sample: &str,
    db: &str,
    user: &str,
    password: &str,
    host: &str,
    salt: &mut dyn FnMut() -> String,
) -> Result<String, String> {
    let mut out = sample.to_string();
    for (placeholder, value) in [
        ("'database_name_here'", db),
        ("'username_here'", user),
        ("'password_here'", password),
    ] {
        if !out.contains(placeholder) {
            return Err(format!("wp-config-sample.php has no {placeholder}"));
        }
        out = out.replacen(placeholder, &php_quote(value), 1);
    }
    out = out.replacen(
        "define( 'DB_HOST', 'localhost' );",
        &format!("define( 'DB_HOST', {} );", php_quote(host)),
        1,
    );
    while let Some(i) = out.find("'put your unique phrase here'") {
        out.replace_range(
            i..i + "'put your unique phrase here'".len(),
            &php_quote(&salt()),
        );
    }
    if let Some(i) = out.find("/* That's all, stop editing!") {
        let nl = if sample.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        out.insert_str(
            i,
            &format!("define( 'WP_ENVIRONMENT_TYPE', 'local' );{nl}{nl}"),
        );
    }
    Ok(out)
}

/// A front controller `.htaccess` for Apache (Symfony's skeleton ships none).
const FRONT_CONTROLLER_HTACCESS: &str = "# Written by Pilotlight: send everything that is not a file to index.php\r\n<IfModule mod_rewrite.c>\r\n    RewriteEngine On\r\n    RewriteCond %{REQUEST_FILENAME} !-f\r\n    RewriteRule ^ index.php [QSA,L]\r\n</IfModule>\r\n";

/// Downloads WordPress into `path` (which must not exist): version check, zip with its SHA-1,
/// one atomic extract. Returns the version.
fn fetch_wordpress(state: &AppState, run: &mut Runner, path: &Path) -> CmdResult<String> {
    use crate::install::{catalog::Layout, download};
    run.step("Finding the latest WordPress");
    let (version, url) =
        parse_wp_offer(&download::get_text(WP_VERSION_CHECK)?).ok_or_else(|| {
            CmdError::Io(
                "wordpress.org's version check answered something Pilotlight could not read".into(),
            )
        })?;
    let sha1 = parse_sha1(&download::get_text(&format!("{url}.sha1"))?)
        .ok_or_else(|| CmdError::Io(format!("no SHA-1 for {url}")))?;
    run.step(&format!("Downloading WordPress {version}"));
    run.line(&url);
    let downloads = state.paths.home.join("downloads");
    let zip = downloads.join(format!("wordpress-{version}.zip"));
    let mut last = 0u64;
    let result = download::download(
        &url,
        &zip,
        &download::Expect::Sha1(sha1),
        &CANCEL,
        &mut |done, total| {
            let mb = done / (1024 * 1024);
            if mb >= last + 5 || total == Some(done) {
                last = mb;
                run.line(&match total {
                    Some(t) => format!("{mb} of {} MB", t / (1024 * 1024)),
                    None => format!("{mb} MB"),
                });
            }
        },
    );
    if let Err(e) = result {
        return Err(match e {
            CmdError::Cancelled(_) => CmdError::Cancelled("the new site was cancelled".into()),
            other => other,
        });
    }
    run.line("SHA-1 matches.");
    run.step("Unpacking WordPress");
    let n = crate::install::extract::extract(&zip, path, &Layout::StripTop, false);
    let _ = std::fs::remove_file(&zip);
    run.line(&format!("{} files", n?));
    Ok(version)
}

fn remove_half_made(run: &mut Runner, path: &Path) {
    if path.exists() {
        run.line("Removing the half-made folder...");
        if let Err(err) = std::fs::remove_dir_all(path) {
            run.line(&format!("Could not remove {}: {err}", win_path(path)));
        }
    }
}

/// The MySQL database and `wp-config.php` for a freshly unpacked WordPress. A database that
/// cannot be created is a warning (WordPress's install page says so too); everything else fails.
fn configure_wordpress(
    state: &AppState,
    run: &mut Runner,
    name: &str,
    path: &Path,
    warnings: &mut Vec<String>,
) -> CmdResult<()> {
    let db = name.replace('-', "_");
    let login = mysql::login(state);
    let (client, port) = mysql::client(state)
        .ok_or_else(|| CmdError::not_found("no MySQL client (mysql.exe) is configured"))?;
    run.step(&format!("Creating the MySQL database {db}"));
    let sql = format!(
        "CREATE DATABASE IF NOT EXISTS `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    );
    if !run.run(&mut mysql::cmd(&client, port, &login, &sql))? {
        warnings.push(format!("the MySQL database {db} could not be created; create it on the Databases page, then open the site"));
    }
    run.step("Writing wp-config.php");
    let sample = std::fs::read_to_string(path.join("wp-config-sample.php"))
        .map_err(|e| CmdError::Io(format!("cannot read wp-config-sample.php: {e}")))?;
    let mut salts = (0..8).map(|_| wp_salt()).collect::<CmdResult<Vec<_>>>()?;
    let text = wp_config(
        &sample,
        &db,
        &login.0,
        &login.1,
        &format!("127.0.0.1:{port}"),
        &mut || salts.pop().unwrap_or_default(),
    )
    .map_err(CmdError::Io)?;
    crate::util::fs::write_atomic(&path.join("wp-config.php"), text.as_bytes())?;
    run.line(&win_path(&path.join("wp-config.php")));
    Ok(())
}

/// After `composer create-project` for Symfony or any package: an Apache `.htaccess` when the
/// web root has a front controller and none, and APP_URL when it is a Laravel-style app.
fn finish_composer_project(run: &mut Runner, path: &Path, url: &str, warnings: &mut Vec<String>) {
    let web = ["public", "web"]
        .iter()
        .map(|d| path.join(d))
        .find(|d| d.join("index.php").is_file());
    if let Some(web) = web {
        let ht = web.join(".htaccess");
        if !ht.exists() {
            run.step("Adding a front controller .htaccess for Apache");
            if let Err(e) = crate::util::fs::write_atomic(&ht, FRONT_CONTROLLER_HTACCESS.as_bytes())
            {
                warnings.push(format!("could not write {}: {e}", win_path(&ht)));
            }
        }
    }
    if path.join("artisan").is_file() {
        if let Some(text) = crate::ops::artisan::read_env(path) {
            run.step("Setting APP_URL");
            let text = crate::ops::artisan::set_env_value(&text, "APP_URL", url);
            if let Err(e) = crate::util::fs::write_atomic(&path.join(".env"), text.as_bytes()) {
                warnings.push(format!("could not set APP_URL in .env: {e}"));
            }
        }
    }
}

/// Creates the site. Output streams through `emit`; the folder is removed again if the main step
/// fails or is cancelled (it did not exist before). Later steps that fail become warnings.
pub fn create(
    state: &AppState,
    req: &NewSiteRequest,
    emit: &dyn Fn(NewSiteProgress),
) -> CmdResult<NewSiteReport> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err(CmdError::Busy("a new site is already being created".into()));
    }
    let _running = RunningGuard;
    CANCEL.store(false, Ordering::SeqCst);
    let started = Instant::now();

    let name = req.name.trim().to_string();
    let template = TEMPLATES
        .iter()
        .find(|t| t.0 == req.template)
        .ok_or_else(|| CmdError::invalid(format!("unknown template: {}", req.template)))?;
    if !["sqlite", "mysql", "pgsql"].contains(&req.database.as_str()) {
        return Err(CmdError::invalid(format!(
            "unknown database: {}",
            req.database
        )));
    }
    if template.2 == Source::AnyComposer {
        parse_package(req.package.as_deref().unwrap_or("")).map_err(CmdError::invalid)?;
    }
    let name_check = check_name(state, &name);
    if name_check.level == "fail" {
        return Err(CmdError::invalid(name_check.detail));
    }
    let env = preflight(state);
    let blocked = blockers(&env.checks, template.0, &req.database, req.build_assets);
    if let Some(b) = blocked.first() {
        return Err(CmdError::invalid(format!("{}: {}", b.label, b.detail)));
    }

    let dir = site_ops::sites_dir(state);
    let path = dir.join(&name);
    let domain = format!("{name}.{}", env.tld);
    let url = format!("{}://{domain}", env.scheme);
    let _ = std::fs::create_dir_all(&state.paths.logs);
    let log_path = state.paths.logs.join(format!("new-site-{name}.log"));
    let mut run = Runner {
        emit,
        log: std::fs::File::create(&log_path).ok(),
        quiet: None,
    };
    let mut warnings = Vec::new();

    let report =
        |name: String, domain: String, warnings: Vec<String>, note: Option<String>| NewSiteReport {
            name,
            domain,
            path: win_path(&path),
            warnings,
            note,
            millis: started.elapsed().as_millis() as u64,
        };

    let (package, version, label) = match template.2 {
        Source::Blank => {
            run.step("Creating the folder");
            std::fs::create_dir_all(path.join("public"))?;
            crate::util::fs::write_atomic(
                &path.join("public").join("index.php"),
                BLANK_INDEX.replace("{domain}", &domain).as_bytes(),
            )?;
            run.line(&win_path(&path.join("public").join("index.php")));
            return Ok(report(name, domain, warnings, None));
        }
        Source::WordPress => {
            let version = match fetch_wordpress(state, &mut run, &path) {
                Ok(v) => v,
                Err(e) => {
                    // a download or unpack that stopped half way must not block the next try
                    remove_half_made(&mut run, &path);
                    return Err(e);
                }
            };
            let configured = configure_wordpress(state, &mut run, &name, &path, &mut warnings);
            if let Err(e) = configured {
                remove_half_made(&mut run, &path);
                return Err(e);
            }
            run.step("Done");
            let note = format!("WordPress {version} is unpacked and wp-config.php is written. Open the site to finish WordPress's install (site title and admin user).");
            return Ok(report(name, domain, warnings, Some(note)));
        }
        Source::Composer(p) => (p.to_string(), None, template.1.to_string()),
        Source::AnyComposer => {
            let (p, v) =
                parse_package(req.package.as_deref().unwrap_or("")).map_err(CmdError::invalid)?;
            let label = p.clone();
            (p, v, label)
        }
    };

    let folder = state.cfg().versions.get("php").cloned().unwrap_or_default();
    let php_exe = php::discover::php_root(&state.root())
        .join(&folder)
        .join("php.exe");
    let (path_var, _) = site_ops::stack_path(state, &dir);
    let composer = find_composer(state, &path_var)
        .ok_or_else(|| CmdError::not_found("Composer was not found"))?;

    run.step(&format!("Downloading {label} with Composer"));
    let mut c = Command::new(&php_exe);
    c.args(["-d", "memory_limit=-1"])
        .arg(&composer)
        .args(["create-project", &package, &name]);
    if let Some(v) = &version {
        c.arg(v);
    }
    c.args([
        "--no-interaction",
        "--prefer-dist",
        "--no-progress",
        "--no-ansi",
    ])
    .current_dir(&dir)
    .env("PATH", &path_var)
    .env("COMPOSER_NO_INTERACTION", "1");
    run.quiet = Some("Deprecation Notice:");
    let made = run.run(&mut c);
    run.quiet = None;
    let failed = match &made {
        Ok(true) => None,
        Ok(false) => Some(CmdError::Io(format!(
            "Composer failed; the output is in {}",
            win_path(&log_path)
        ))),
        Err(e) => Some(e.clone()),
    };
    if let Some(e) = failed {
        remove_half_made(&mut run, &path);
        return Err(e);
    }

    if !is_laravel(template.0) {
        finish_composer_project(&mut run, &path, &url, &mut warnings);
        run.step("Done");
        return Ok(report(name, domain, warnings, None));
    }

    // .env: APP_URL, and the database
    let env_path = path.join(".env");
    match crate::ops::artisan::read_env(&path) {
        None => warnings.push(
            "the project has no .env file; copy .env.example and run php artisan key:generate"
                .into(),
        ),
        Some(mut text) => {
            run.step("Setting APP_URL");
            text = crate::ops::artisan::set_env_value(&text, "APP_URL", &url);
            if let Some(t) = crate::ops::mail::new_site_env(state, &text) {
                run.step("Sending mail to Mailpit");
                text = t;
            }
            if req.database == "mysql" {
                if let Some((client, port)) = mysql::client(state) {
                    let login = mysql::login(state);
                    let db = name.replace('-', "_");
                    run.step(&format!("Creating the MySQL database {db}"));
                    let sql = format!("CREATE DATABASE IF NOT EXISTS `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci");
                    match run.run(&mut mysql::cmd(&client, port, &login, &sql)) {
                        Ok(true) => {
                            for (k, v) in [
                                ("DB_CONNECTION", "mysql".to_string()),
                                ("DB_HOST", "127.0.0.1".into()),
                                ("DB_PORT", port.to_string()),
                                ("DB_DATABASE", db.clone()),
                                ("DB_USERNAME", env_quote(&login.0)),
                                ("DB_PASSWORD", env_quote(&login.1)),
                            ] {
                                text = set_env_uncomment(&text, k, &v);
                            }
                        }
                        Ok(false) => warnings.push(format!(
                            "the MySQL database {db} could not be created; the site uses SQLite"
                        )),
                        Err(e) => return Err(e),
                    }
                }
            }
            if req.database == "pgsql" {
                if let Some((client, port)) = crate::ops::postgres::client(state) {
                    let conn = crate::ops::postgres::PgConn {
                        client,
                        port,
                        user: crate::ops::postgres::USER.into(),
                    };
                    let db = name.replace('-', "_");
                    run.step(&format!("Creating the PostgreSQL database {db}"));
                    let exists = conn
                        .query(crate::ops::postgres::EXISTING)
                        .map(|out| out.lines().any(|l| l == db))
                        .unwrap_or(false);
                    let created = if exists {
                        Ok(true)
                    } else {
                        let mut c = conn.psql("postgres");
                        c.args([
                            "-c",
                            &format!(
                                "CREATE DATABASE {} ENCODING 'UTF8'",
                                crate::ops::postgres::quote_ident(&db)
                            ),
                        ]);
                        run.run(&mut c)
                    };
                    match created {
                        Ok(true) => {
                            for (k, v) in [
                                ("DB_CONNECTION", "pgsql".to_string()),
                                ("DB_HOST", "127.0.0.1".into()),
                                ("DB_PORT", port.to_string()),
                                ("DB_DATABASE", db.clone()),
                                ("DB_USERNAME", crate::ops::postgres::USER.into()),
                                ("DB_PASSWORD", String::new()),
                            ] {
                                text = set_env_uncomment(&text, k, &v);
                            }
                        }
                        Ok(false) => warnings.push(format!("the PostgreSQL database {db} could not be created; the site uses SQLite")),
                        Err(e) => return Err(e),
                    }
                }
            }
            crate::util::fs::write_atomic(&env_path, text.as_bytes())?;
            let server_db = match req.database.as_str() {
                "mysql" => text.contains("DB_CONNECTION=mysql"),
                "pgsql" => text.contains("DB_CONNECTION=pgsql"),
                _ => false,
            };
            if server_db {
                run.step("Running the migrations");
                let mut m = Command::new(&php_exe);
                m.args([
                    "artisan",
                    "migrate",
                    "--force",
                    "--no-interaction",
                    "--no-ansi",
                ])
                .current_dir(&path)
                .env("PATH", &path_var);
                if !run.run(&mut m)? {
                    warnings.push("php artisan migrate failed; run it from Tools once the database is reachable".into());
                }
            }
        }
    }

    let assets = req.build_assets || template.0 != "laravel";
    if assets {
        let cmd_exe = crate::util::win::system_dir().join("cmd.exe");
        let npm = |args: &str| {
            let mut c = Command::new(&cmd_exe);
            c.raw_arg(format!("/d /s /c \"npm {args}\""))
                .current_dir(&path)
                .env("PATH", &path_var)
                .env("NO_COLOR", "1")
                .env("CI", "1");
            c
        };
        run.step("Installing npm packages");
        if run.run(&mut npm("install --no-audit --no-fund"))? {
            run.step("Building the assets");
            if !run.run(&mut npm("run build"))? {
                warnings.push("npm run build failed; run Vite from Tools to see why".into());
            }
        } else {
            warnings.push("npm install failed; run it in the site's terminal".into());
        }
    }

    run.step("Done");
    Ok(report(name, domain, warnings, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(level: &str, gates: &[&str]) -> NewSiteCheck {
        check("x", "X", level, "", gates)
    }

    #[test]
    fn new_templates_have_their_own_gates() {
        let mysql_login = vec![c("fail", &["mysql", "wpdb"])];
        assert_eq!(
            blockers(&mysql_login, "wordpress", "sqlite", false).len(),
            1,
            "WordPress always needs MySQL"
        );
        assert!(blockers(&mysql_login, "symfony", "sqlite", false).is_empty());
        let old_php = vec![c("fail", &["php82"])];
        assert!(
            blockers(&old_php, "wordpress", "sqlite", false).is_empty(),
            "PHP 8.1 is fine for WordPress"
        );
        assert!(
            blockers(&old_php, "composer", "sqlite", false).is_empty(),
            "a package states its own PHP needs"
        );
        assert_eq!(blockers(&old_php, "symfony", "sqlite", false).len(), 1);
        let no_composer = vec![c("fail", &["composer"])];
        assert!(
            blockers(&no_composer, "wordpress", "mysql", false).is_empty(),
            "WordPress is a zip"
        );
        assert_eq!(blockers(&no_composer, "composer", "sqlite", false).len(), 1);
        let no_mysqli = vec![c("fail", &["wp"])];
        assert!(
            blockers(&no_mysqli, "laravel", "mysql", false).is_empty(),
            "Laravel uses pdo_mysql"
        );
        assert_eq!(blockers(&no_mysqli, "wordpress", "sqlite", false).len(), 1);
        assert!(is_laravel("vue") && !is_laravel("symfony") && !is_laravel("composer"));
    }

    #[test]
    fn packages() {
        assert_eq!(
            parse_package(" cakephp/app "),
            Ok(("cakephp/app".into(), None))
        );
        assert_eq!(
            parse_package("drupal/recommended-project:^11"),
            Ok(("drupal/recommended-project".into(), Some("^11".into())))
        );
        assert_eq!(
            parse_package("yiisoft/yii2-app-basic:2.0.*"),
            Ok(("yiisoft/yii2-app-basic".into(), Some("2.0.*".into())))
        );
        assert!(parse_package("").is_err());
        assert!(parse_package("cakephp").is_err());
        assert!(
            parse_package("CakePHP/App").is_err(),
            "Composer names are lowercase"
        );
        assert!(parse_package("a/b/c").is_err());
        assert!(parse_package("-x/app").is_err());
        assert!(
            parse_package("a/b:--repository=evil").is_err(),
            "no options smuggled in as a version"
        );
        assert!(parse_package("a/b:").is_err());
        assert!(parse_package("a/b:1.0;calc").is_err());
    }

    #[test]
    fn wordpress_offer_and_checksum() {
        let json = r#"{"offers":[{"response":"upgrade","download":"https:\/\/downloads.wordpress.org\/release\/wordpress-7.1.4.zip","packages":{"full":"https:\/\/downloads.wordpress.org\/release\/wordpress-7.1.4.zip"},"version":"7.1.4","php_version":"7.4"}]}"#;
        assert_eq!(
            parse_wp_offer(json),
            Some((
                "7.1.4".into(),
                "https://downloads.wordpress.org/release/wordpress-7.1.4.zip".into()
            ))
        );
        assert_eq!(
            parse_wp_offer(r#"{"offers":[{"version":"1","download":"http://x/wp.zip"}]}"#),
            None,
            "HTTPS only"
        );
        assert_eq!(parse_wp_offer("<html>"), None);
        assert_eq!(
            parse_sha1("B552C39CD95D89895B4E7A55AF53A03687AFF4F6\n").as_deref(),
            Some("b552c39cd95d89895b4e7a55af53a03687aff4f6")
        );
        assert_eq!(parse_sha1("<html>Not found</html>"), None);
    }

    #[test]
    fn writes_wp_config() {
        let sample = "<?php\r\ndefine( 'DB_NAME', 'database_name_here' );\r\ndefine( 'DB_USER', 'username_here' );\r\ndefine( 'DB_PASSWORD', 'password_here' );\r\ndefine( 'DB_HOST', 'localhost' );\r\ndefine( 'AUTH_KEY',         'put your unique phrase here' );\r\ndefine( 'NONCE_SALT',       'put your unique phrase here' );\r\n/* That's all, stop editing! Happy publishing. */\r\n";
        let mut n = 0;
        let out = wp_config(
            sample,
            "my_blog",
            "root",
            r"it's\x",
            "127.0.0.1:3306",
            &mut || {
                n += 1;
                format!("salt{n}")
            },
        )
        .unwrap();
        assert!(out.contains("define( 'DB_NAME', 'my_blog' );"));
        assert!(out.contains(r"define( 'DB_PASSWORD', 'it\'s\\x' );"));
        assert!(out.contains("define( 'DB_HOST', '127.0.0.1:3306' );"));
        assert!(
            out.contains("'salt1'")
                && out.contains("'salt2'")
                && !out.contains("put your unique phrase")
        );
        assert!(out.contains("define( 'WP_ENVIRONMENT_TYPE', 'local' );\r\n\r\n/* That's all"));
        assert!(wp_config("<?php", "a", "b", "c", "d", &mut String::new).is_err());
    }

    #[test]
    fn wp_salts_are_random_and_safe() {
        let (a, b) = (wp_salt().unwrap(), wp_salt().unwrap());
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert!(!a.contains('\'') && !a.contains('\\'));
    }

    #[test]
    fn names() {
        assert!(validate_name("my-app").is_ok());
        assert!(validate_name("app2").is_ok());
        assert!(validate_name("").is_err());
        assert!(validate_name("My App").is_err(), "must already be clean");
        assert!(validate_name("-x").is_err());
        assert!(
            validate_name("con").is_err()
                && validate_name("com1").is_err()
                && validate_name("lpt9").is_err()
        );
        assert!(validate_name("company").is_ok() && validate_name("com").is_ok());
    }

    #[test]
    fn options_are_blocked_only_by_their_own_failures() {
        let checks = vec![
            c("fail", &["kit", "assets"]),
            c("fail", &["mysql"]),
            c("warn", &["composer"]),
        ];
        assert!(blockers(&checks, "blank", "sqlite", false).is_empty());
        assert!(
            blockers(&checks, "laravel", "sqlite", false).is_empty(),
            "plain Laravel needs no Node"
        );
        assert_eq!(
            blockers(&checks, "laravel", "sqlite", true).len(),
            1,
            "building assets does"
        );
        assert_eq!(
            blockers(&checks, "react", "sqlite", false).len(),
            1,
            "kits always build"
        );
        assert_eq!(blockers(&checks, "laravel", "mysql", false).len(), 1);
        assert!(
            blockers(&checks, "blank", "mysql", false).is_empty(),
            "blank sites have no database"
        );
        let pg = vec![c("fail", &["pgsql"])];
        assert_eq!(blockers(&pg, "livewire", "pgsql", false).len(), 1);
        assert!(
            blockers(&pg, "laravel", "mysql", false).is_empty(),
            "a stopped PostgreSQL does not block MySQL"
        );
        assert!(
            blockers(&pg, "wordpress", "pgsql", false).is_empty(),
            "WordPress always uses MySQL"
        );
        let all = vec![c("fail", &["all"])];
        assert_eq!(blockers(&all, "blank", "sqlite", false).len(), 1);
    }

    #[test]
    fn node_versions() {
        assert_eq!(node_version("v22.12.0\r\n"), Some(vec![22, 12, 0]));
        assert!(node_version("v20.18.3").unwrap().as_slice() < MIN_NODE.as_slice());
        assert!(node_version("v20.19.0").unwrap().as_slice() >= MIN_NODE.as_slice());
        assert_eq!(node_version("nope"), None);
    }

    #[test]
    fn env_values_are_quoted_when_needed() {
        assert_eq!(env_quote(""), "");
        assert_eq!(env_quote("s3cret.Pw-1"), "s3cret.Pw-1");
        assert_eq!(env_quote("has space#"), "'has space#'");
        assert_eq!(env_quote("it's $x"), "\"it's $x\"");
        assert_eq!(env_quote(r#"a'b"c\d"#), r#""a'b\"c\\d""#);
    }

    #[test]
    fn uncomments_db_settings() {
        let env = "DB_CONNECTION=sqlite\r\n# DB_HOST=127.0.0.1\r\n# DB_DATABASE=laravel\r\n";
        let out = set_env_uncomment(env, "DB_CONNECTION", "mysql");
        let out = set_env_uncomment(&out, "DB_HOST", "127.0.0.1");
        let out = set_env_uncomment(&out, "DB_DATABASE", "my_app");
        let out = set_env_uncomment(&out, "DB_PASSWORD", "");
        assert_eq!(
            out,
            "DB_CONNECTION=mysql\r\nDB_HOST=127.0.0.1\r\nDB_DATABASE=my_app\r\nDB_PASSWORD=\r\n"
        );
    }

    /// Live: real Laragon root, scratch home and sites folder. `cargo test live_new_site -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_new_site() {
        use crate::config::{AppPaths, PilotlightJson};
        let home = std::path::PathBuf::from(std::env::var("PILOTLIGHT_LIVE_HOME").unwrap());
        let www = home.join("www");
        std::fs::create_dir_all(&www).unwrap();
        let paths = AppPaths::from_home(home.clone(), false);
        let mut cfg = PilotlightJson {
            root: "C:\\laragon".into(),
            ..Default::default()
        };
        cfg.versions
            .insert("php".into(), "php-8.4.27-nts-Win32-vs17-x64".into());
        cfg.versions.insert(
            "mysql".into(),
            std::env::var("PILOTLIGHT_LIVE_MYSQL").unwrap_or_default(),
        );
        cfg.prefs.sites_dir = www.to_string_lossy().into_owned();
        let state = AppState::new(paths, cfg);
        let env = preflight(&state);
        for c in &env.checks {
            println!(
                "{:5} {:12} {:?} {} fix={:?}",
                c.level, c.label, c.gates, c.detail, c.fix
            );
        }
        println!("name: {:?}", check_name(&state, "pilotlight-live").detail);
        let template = std::env::var("PILOTLIGHT_LIVE_TEMPLATE").unwrap_or_else(|_| "blank".into());
        let db = std::env::var("PILOTLIGHT_LIVE_DB").unwrap_or_else(|_| "sqlite".into());
        let req = NewSiteRequest {
            name: "pilotlight-live".into(),
            template,
            database: db,
            build_assets: std::env::var("PILOTLIGHT_LIVE_ASSETS").is_ok(),
            package: std::env::var("PILOTLIGHT_LIVE_PACKAGE").ok(),
        };
        if std::env::var("PILOTLIGHT_LIVE_CANCEL").is_ok() {
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(8));
                cancel();
            });
        }
        let r = create(&state, &req, &|p| {
            if let Some(s) = p.step {
                println!("STEP {s}");
            }
            if let Some(l) = p.line {
                println!("  | {l}");
            }
        });
        println!("{r:?}");
    }

    /// Live: WordPress, Symfony and a Composer package in a scratch stack made by
    /// `install::tests::live_serve` (Apache 8089, MariaDB 3307). Installs Composer into it,
    /// starts both services, creates the three sites, checks them, stops everything.
    /// `PILOTLIGHT_LIVE_SERVE=<that folder> cargo test live_new_templates -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_new_templates() {
        use crate::config::AppPaths;
        let base = std::path::PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
        let paths = AppPaths::from_home(base.join("home"), false);
        let cfg = crate::config::load(&paths).unwrap();
        let state = AppState::new(paths, cfg);
        if !state
            .root()
            .join("bin")
            .join("composer")
            .join("composer.phar")
            .is_file()
        {
            let r = crate::install::install(&state, crate::types::Tool::Composer, None, &|_| {});
            println!("composer: {:?}", r.map(|r| r.version));
        }
        crate::ops::databases::start_server(&state, crate::types::DbEngine::Mysql).unwrap();
        crate::ops::lifecycle::start(&state, "apache").unwrap();
        std::thread::sleep(Duration::from_secs(3));

        let env = preflight(&state);
        for c in &env.checks {
            println!("{:5} {:12} {:?} {}", c.level, c.label, c.gates, c.detail);
        }
        let mut failures = Vec::new();
        let mut check = |what: &str, ok: bool| {
            println!("{} {what}", if ok { "ok  " } else { "FAIL" });
            if !ok {
                failures.push(what.to_string());
            }
        };
        let say = |p: NewSiteProgress| {
            if let Some(s) = p.step {
                println!("STEP {s}");
            }
        };
        let make = |name: &str, template: &str, package: Option<&str>| {
            let req = NewSiteRequest {
                name: name.into(),
                template: template.into(),
                database: "sqlite".into(),
                build_assets: false,
                package: package.map(String::from),
            };
            let r = create(&state, &req, &say);
            println!("{name}: {r:?}");
            r
        };
        let www = site_ops::sites_dir(&state);

        // WordPress: files, wp-config, database, and its install page talks to MySQL
        let wp = make("kl-wp", "wordpress", None);
        check(
            "wordpress created",
            wp.as_ref()
                .is_ok_and(|r| r.warnings.is_empty() && r.note.is_some()),
        );
        let cfg_text =
            std::fs::read_to_string(www.join("kl-wp").join("wp-config.php")).unwrap_or_default();
        check(
            "wp-config has the database",
            cfg_text.contains("'kl_wp'")
                && cfg_text.contains("'127.0.0.1:3307'")
                && !cfg_text.contains("put your unique phrase"),
        );
        match crate::install::download::get_text("http://127.0.0.1:8089/kl-wp/wp-admin/install.php")
        {
            Ok(body) => check(
                "install page connects to MySQL",
                body.contains("WordPress")
                    && !body.contains("Error establishing a database connection"),
            ),
            Err(e) => check(&format!("install page: {e}"), false),
        }

        // Symfony: skeleton, an .htaccess, and its console runs
        let sym = make("kl-sym", "symfony", None);
        check("symfony created", sym.is_ok());
        check(
            "symfony .htaccess",
            www.join("kl-sym")
                .join("public")
                .join(".htaccess")
                .is_file(),
        );
        let php_exe = php::discover::php_root(&state.root())
            .join(&state.cfg().versions["php"])
            .join("php.exe");
        let about = capture(
            Command::new(&php_exe)
                .args(["bin/console", "about"])
                .current_dir(www.join("kl-sym")),
            Duration::from_secs(60),
        );
        check(
            "bin/console about",
            about
                .as_ref()
                .is_some_and(|(ok, t)| *ok && t.contains("Symfony")),
        );

        // any package, with a version constraint
        let slim = make("kl-slim", "composer", Some("slim/slim-skeleton:^4"));
        check(
            "slim created",
            slim.is_ok()
                && www
                    .join("kl-slim")
                    .join("public")
                    .join("index.php")
                    .is_file(),
        );
        check(
            "bad package refused before any work",
            make("kl-bad", "composer", Some("not a package")).is_err()
                && !www.join("kl-bad").exists(),
        );

        let report = crate::ops::lifecycle::stop_all(&state);
        println!("stop_all: {report:?}");
        assert!(failures.is_empty(), "{failures:#?}");
    }
}
