//! New site wizard: a blank PHP site, Laravel (`composer create-project laravel/laravel`) or a
//! Laravel starter kit (React, Vue, Livewire), with SQLite or a MySQL database.
//!
//! Every option is checked before it is offered ([`preflight`]): the PHP version and the
//! extensions Composer and Laravel need (with a one-click fix when the DLL is there), Composer,
//! Node for the starter kits, the MySQL login for a MySQL database, and whether Packagist is
//! reachable. [`create`] runs the same checks again and refuses what would not work.
//!
//! The Laravel installer is not needed: the starter kits are Composer packages too, which is
//! what `laravel new` uses under the hood.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use crate::error::{CmdError, CmdResult};
use crate::ops::{sites as site_ops, win_path};
use crate::services::job::Job;
use crate::state::AppState;
use crate::types::{NewSiteCheck, NewSiteEnv, NewSiteFix, NewSiteProgress, NewSiteReport, NewSiteRequest};
use crate::{php, sites};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Composer or npm on a slow connection.
const STEP_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// Laravel 12 and the starter kits need PHP 8.2.
const MIN_PHP: [u64; 2] = [8, 2];
/// Vite 7 needs Node 20.19 (or 22.12).
const MIN_NODE: [u64; 2] = [20, 19];

/// (template id, label, Composer package). `blank` has no package.
pub const TEMPLATES: &[(&str, &str, Option<&str>)] = &[
    ("blank", "Blank PHP", None),
    ("laravel", "Laravel", Some("laravel/laravel")),
    ("react", "Laravel + React", Some("laravel/react-starter-kit")),
    ("vue", "Laravel + Vue", Some("laravel/vue-starter-kit")),
    ("livewire", "Laravel + Livewire", Some("laravel/livewire-starter-kit")),
];

/// Extensions Composer and Laravel cannot do without (as `php -m` names them, lowercased).
const REQUIRED_EXT: &[&str] = &["openssl", "mbstring", "fileinfo", "curl", "tokenizer", "ctype", "dom", "xml", "pdo", "filter"];

static RUNNING: AtomicBool = AtomicBool::new(false);
static CANCEL: AtomicBool = AtomicBool::new(false);
static CURRENT: Mutex<Option<Arc<Job>>> = Mutex::new(None);

fn check(id: &str, label: &str, level: &str, detail: impl Into<String>, gates: &[&str]) -> NewSiteCheck {
    NewSiteCheck {
        id: id.into(),
        label: label.into(),
        level: level.into(),
        detail: detail.into(),
        gates: gates.iter().map(|g| g.to_string()).collect(),
        fix: None,
    }
}

/// The gates an option depends on (pure): a starter kit needs everything Laravel needs, plus Node.
pub fn gates_for(template: &str, database: &str, assets: bool) -> Vec<&'static str> {
    let mut g = vec!["all"];
    if template != "blank" {
        g.push("laravel");
        g.push(if database == "mysql" { "mysql" } else { "sqlite" });
        if template != "laravel" {
            g.push("kit");
        }
        if assets || template != "laravel" {
            g.push("assets");
        }
    }
    g
}

/// The failing checks that stand in the way of these options (pure).
pub fn blockers<'a>(checks: &'a [NewSiteCheck], template: &str, database: &str, assets: bool) -> Vec<&'a NewSiteCheck> {
    let gates = gates_for(template, database, assets);
    checks.iter().filter(|c| c.level == "fail" && c.gates.iter().any(|g| gates.contains(&g.as_str()))).collect()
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
    let device = DEVICES.contains(&name) || ((name.starts_with("com") || name.starts_with("lpt")) && name.len() == 4 && name.as_bytes()[3].is_ascii_digit());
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
    if dir.join(name).exists() {
        return check("name", "Name", "fail", format!("{} already exists", win_path(&dir.join(name))), &["all"]);
    }
    if let Some(f) = site_ops::found(state).into_iter().find(|f| f.name == name) {
        return check("name", "Name", "fail", format!("the folder {} is already served as {}", win_path(&f.path), f.domain), &["all"]);
    }
    let tld = site_ops::tld(state);
    check("name", "Name", "ok", format!("{}://{name}.{tld}", site_ops::scheme(state)), &["all"])
}

/// Runs a short command and returns (success, stdout + stderr), or `None` if it did not start
/// or ran past `timeout` (it is killed).
fn capture(cmd: &mut Command, timeout: Duration) -> Option<(bool, String)> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW);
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
    let mut text = String::from_utf8_lossy(&r.join().unwrap_or_default()).into_owned();
    text.push_str(&String::from_utf8_lossy(&e.join().unwrap_or_default()));
    status.map(|s| (s.success(), text))
}

/// Loaded PHP modules from `php -m`, lowercased.
fn php_modules(php_exe: &Path) -> Option<Vec<String>> {
    let (ok, text) = capture(Command::new(php_exe).arg("-m"), Duration::from_secs(10))?;
    ok.then(|| text.lines().map(|l| l.trim().to_ascii_lowercase()).filter(|l| !l.is_empty() && !l.starts_with('[')).collect())
}

/// `composer.phar`: Laragon's, else the first one on PATH (next to a composer.bat).
fn find_composer(state: &AppState, path_var: &str) -> Option<PathBuf> {
    let laragon = state.root().join("bin").join("composer").join("composer.phar");
    if laragon.is_file() {
        return Some(laragon);
    }
    std::env::split_paths(path_var).map(|d| d.join("composer.phar")).find(|p| p.is_file())
}

fn find_in(path_var: &str, exe: &str) -> Option<PathBuf> {
    std::env::split_paths(path_var).map(|d| d.join(exe)).find(|p| p.is_file())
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

/// The MySQL client and port of the configured MySQL service.
fn mysql_client(state: &AppState) -> Option<(PathBuf, u16)> {
    let svc = state.resolved().into_iter().find(|s| s.name == "mysql")?;
    let client = svc.bin.parent()?.join("mysql.exe");
    client.is_file().then(|| (client, svc.port.unwrap_or(3306)))
}

fn mysql_cmd(client: &Path, port: u16, sql: &str) -> Command {
    let mut c = Command::new(client);
    c.args(["-h", "127.0.0.1", "-P", &port.to_string(), "-u", "root", "--connect-timeout=3", "-e", sql]);
    c
}

/// Everything the wizard needs to know before offering its options.
pub fn preflight(state: &AppState) -> NewSiteEnv {
    let dir = site_ops::sites_dir(state);
    let (path_var, _) = site_ops::stack_path(state, &dir);
    let mut checks = Vec::new();

    if !dir.is_dir() {
        checks.push(check("dir", "Sites folder", "fail", format!("{} does not exist; create it or pick another in Settings", win_path(&dir)), &["all"]));
    }

    // PHP and its extensions
    let folder = state.cfg().versions.get("php").cloned();
    let php_dir = folder.as_ref().map(|f| php::discover::php_root(&state.root()).join(f));
    let php_exe = php_dir.as_ref().map(|d| d.join("php.exe")).filter(|p| p.is_file());
    let php_version = folder.as_deref().map(php::discover::parse_version);
    match (&php_exe, &php_version) {
        (Some(_), Some(v)) if php::discover::version_key(v).as_slice() >= MIN_PHP.as_slice() => {
            checks.push(check("php", "PHP", "ok", format!("PHP {v}"), &["laravel"]));
        }
        (Some(_), Some(v)) => {
            checks.push(check("php", "PHP", "fail", format!("PHP {v} is too old for Laravel 12; switch to 8.2 or newer on the PHP page"), &["laravel"]));
        }
        _ => checks.push(check("php", "PHP", "fail", "no PHP version is selected; pick one on the PHP page", &["laravel"])),
    }
    if let (Some(exe), Some(dir), Some(folder)) = (&php_exe, &php_dir, &folder) {
        if !php::ini::ini_path(dir).is_file() {
            let mut c = check("php.ini", "php.ini", "fail", "this PHP has no php.ini, so Composer cannot use HTTPS or the extensions Laravel needs", &["laravel"]);
            c.fix = Some(NewSiteFix::CreatePhpIni { folder: folder.clone() });
            checks.push(c);
        } else {
            match php_modules(exe) {
                None => checks.push(check("php-run", "PHP", "fail", format!("{} did not run", win_path(exe)), &["laravel"])),
                Some(mods) => {
                    let have_dll = php::ini::available(&dir.join("ext"));
                    let mut ext = |name: &str, level: &str, why: &str, gates: &[&str]| {
                        if mods.iter().any(|m| m == name) {
                            return;
                        }
                        let mut c = check(&format!("ext:{name}"), &format!("{name} extension"), level, why, gates);
                        if have_dll.iter().any(|h| h == name) {
                            c.fix = Some(NewSiteFix::EnableExtension { folder: folder.clone(), name: name.to_string() });
                        } else {
                            c.detail.push_str(&format!(" (ext\\php_{name}.dll is not in this PHP folder)"));
                        }
                        checks.push(c);
                    };
                    for name in REQUIRED_EXT {
                        ext(name, "fail", "Composer and Laravel need it", &["laravel"]);
                    }
                    ext("zip", "warn", "without it Composer downloads packages much more slowly", &["laravel"]);
                    ext("pdo_sqlite", "fail", "needed for an SQLite database", &["sqlite"]);
                    ext("pdo_mysql", "fail", "needed for a MySQL database", &["mysql"]);
                }
            }
        }
    }

    // Composer and Packagist
    match find_composer(state, &path_var) {
        Some(p) => checks.push(check("composer", "Composer", "ok", win_path(&p), &["laravel"])),
        None => checks.push(check("composer", "Composer", "fail", "composer.phar was not found in bin\\composer or on PATH", &["laravel"])),
    }
    if !packagist_reachable() {
        checks.push(check("network", "Packagist", "warn", "repo.packagist.org cannot be reached; only packages in Composer's cache will install", &["laravel"]));
    }

    // Node, for the starter kits and asset builds
    let node = find_in(&path_var, "node.exe");
    let npm = find_in(&path_var, "npm.cmd");
    match (&node, &npm) {
        (Some(n), Some(_)) => {
            let v = capture(Command::new(n).arg("--version"), Duration::from_secs(10)).and_then(|(_, t)| node_version(&t));
            match v {
                Some(v) if v.as_slice() >= MIN_NODE.as_slice() => {
                    let s = v.iter().map(u64::to_string).collect::<Vec<_>>().join(".");
                    checks.push(check("node", "Node", "ok", format!("Node {s}"), &["kit", "assets"]));
                }
                Some(v) => {
                    let s = v.iter().map(u64::to_string).collect::<Vec<_>>().join(".");
                    checks.push(check("node", "Node", "fail", format!("Node {s} is too old for Vite; install 20.19 or newer"), &["kit", "assets"]));
                }
                None => checks.push(check("node", "Node", "fail", format!("{} did not report a version", win_path(n)), &["kit", "assets"])),
            }
        }
        _ => checks.push(check("node", "Node", "fail", "Node and npm were not found on PATH; the starter kits need them to build", &["kit", "assets"])),
    }

    // MySQL
    match mysql_client(state) {
        None => checks.push(check("mysql", "MySQL", "fail", "no MySQL service with a mysql.exe client is configured", &["mysql"])),
        Some((client, port)) => match capture(&mut mysql_cmd(&client, port, "SELECT 1"), Duration::from_secs(8)) {
            Some((true, _)) => checks.push(check("mysql", "MySQL", "ok", format!("root on port {port}"), &["mysql"])),
            Some((false, out)) if out.contains("Access denied") => checks.push(check("mysql", "MySQL", "fail", "the root user has a password; pick SQLite and set DB_PASSWORD in .env yourself", &["mysql"])),
            _ => checks.push(check("mysql", "MySQL", "fail", format!("MySQL is not answering on port {port}; start it first"), &["mysql"])),
        },
    }

    NewSiteEnv {
        checks,
        php: php_version,
        tld: site_ops::tld(state),
        dir: win_path(&dir),
        scheme: site_ops::scheme(state).to_string(),
    }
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
            if !done && body.and_then(|b| b.split_once('=')).is_some_and(|(k, _)| k.trim() == key) {
                done = true;
                let ending = if l.ends_with("\r\n") { "\r\n" } else if l.ends_with('\n') { "\n" } else { "" };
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

/// Last line of a chunk that may hold `\r` progress redraws (pure).
fn clean_line(raw: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(raw);
    let s = s.trim_end_matches(['\r', '\n']);
    let last = s.rsplit('\r').find(|p| !p.trim().is_empty())?;
    Some(last.trim_end().to_string())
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
        (self.emit)(NewSiteProgress { step: Some(s.to_string()), line: None });
    }

    fn line(&mut self, l: &str) {
        if let Some(f) = self.log.as_mut() {
            let _ = writeln!(f, "{l}");
        }
        if self.quiet.is_some_and(|q| l.starts_with(q)) {
            return;
        }
        (self.emit)(NewSiteProgress { step: None, line: Some(l.to_string()) });
    }

    /// Runs `cmd`, streaming its output. `Ok(false)` when it failed; `Cancelled` when stopped.
    fn run(&mut self, cmd: &mut Command) -> CmdResult<bool> {
        if CANCEL.load(Ordering::SeqCst) {
            return Err(CmdError::Cancelled("the new site was cancelled".into()));
        }
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW);
        let (mut child, job) = crate::services::job::spawn_in_job(cmd).map_err(|e| CmdError::Io(format!("cannot start {:?}: {e}", cmd.get_program())))?;
        let job = Arc::new(job);
        *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(job.clone());
        let (tx, rx) = mpsc::channel::<String>();
        let mut readers = Vec::new();
        let pipes: Vec<Box<dyn std::io::Read + Send>> = [child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>), child.stderr.take().map(|p| Box::new(p) as _)]
            .into_iter()
            .flatten()
            .collect();
        for pipe in pipes {
            let tx = tx.clone();
            readers.push(std::thread::spawn(move || {
                let mut r = BufReader::new(pipe);
                let mut buf = Vec::new();
                while r.read_until(b'\n', &mut buf).map(|n| n > 0).unwrap_or(false) {
                    if let Some(l) = clean_line(&buf) {
                        let _ = tx.send(l);
                    }
                    buf.clear();
                }
            }));
        }
        drop(tx);
        let started = Instant::now();
        let mut cancelled = false;
        let status = loop {
            while let Ok(l) = rx.try_recv() {
                self.line(&l);
            }
            if CANCEL.load(Ordering::SeqCst) {
                job.terminate();
                cancelled = true;
            }
            if started.elapsed() > STEP_TIMEOUT {
                job.terminate();
                self.line(&format!("[Kiln stopped it after {} minutes]", STEP_TIMEOUT.as_secs() / 60));
            }
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(_) => break None,
            }
        };
        job.terminate(); // anything it left behind still holding the pipes
        for r in readers {
            let _ = r.join();
        }
        while let Ok(l) = rx.try_recv() {
            self.line(&l);
        }
        *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if cancelled {
            return Err(CmdError::Cancelled("the new site was cancelled".into()));
        }
        Ok(status.is_some_and(|s| s.success()))
    }
}

/// Stops the running creation (its folder is removed when Composer had not finished).
pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
    if let Some(job) = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        job.terminate();
    }
}

struct RunningGuard;
impl Drop for RunningGuard {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

const BLANK_INDEX: &str = r#"<?php
// Created by Kiln. Replace this file with your site.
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

/// Creates the site. Output streams through `emit`; the folder is removed again if the main step
/// fails or is cancelled (it did not exist before). Later steps that fail become warnings.
pub fn create(state: &AppState, req: &NewSiteRequest, emit: &dyn Fn(NewSiteProgress)) -> CmdResult<NewSiteReport> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err(CmdError::Busy("a new site is already being created".into()));
    }
    let _running = RunningGuard;
    CANCEL.store(false, Ordering::SeqCst);
    let started = Instant::now();

    let name = req.name.trim().to_string();
    let template = TEMPLATES.iter().find(|t| t.0 == req.template).ok_or_else(|| CmdError::invalid(format!("unknown template: {}", req.template)))?;
    if !["sqlite", "mysql"].contains(&req.database.as_str()) {
        return Err(CmdError::invalid(format!("unknown database: {}", req.database)));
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
    let mut run = Runner { emit, log: std::fs::File::create(&log_path).ok(), quiet: None };
    let mut warnings = Vec::new();

    let Some(package) = template.2 else {
        run.step("Creating the folder");
        std::fs::create_dir_all(path.join("public"))?;
        crate::util::fs::write_atomic(&path.join("public").join("index.php"), BLANK_INDEX.replace("{domain}", &domain).as_bytes())?;
        run.line(&win_path(&path.join("public").join("index.php")));
        return Ok(NewSiteReport { name, domain, path: win_path(&path), warnings, millis: started.elapsed().as_millis() as u64 });
    };

    let folder = state.cfg().versions.get("php").cloned().unwrap_or_default();
    let php_exe = php::discover::php_root(&state.root()).join(&folder).join("php.exe");
    let (path_var, _) = site_ops::stack_path(state, &dir);
    let composer = find_composer(state, &path_var).ok_or_else(|| CmdError::not_found("Composer was not found"))?;

    run.step(&format!("Downloading {} with Composer", template.1));
    let mut c = Command::new(&php_exe);
    c.args(["-d", "memory_limit=-1"])
        .arg(&composer)
        .args(["create-project", package, &name, "--no-interaction", "--prefer-dist", "--no-progress", "--no-ansi"])
        .current_dir(&dir)
        .env("PATH", &path_var)
        .env("COMPOSER_NO_INTERACTION", "1");
    run.quiet = Some("Deprecation Notice:");
    let made = run.run(&mut c);
    run.quiet = None;
    let failed = match &made {
        Ok(true) => None,
        Ok(false) => Some(CmdError::Io(format!("Composer failed; the output is in {}", win_path(&log_path)))),
        Err(e) => Some(e.clone()),
    };
    if let Some(e) = failed {
        if path.exists() {
            run.line("Removing the half-made folder...");
            if let Err(err) = std::fs::remove_dir_all(&path) {
                run.line(&format!("Could not remove {}: {err}", win_path(&path)));
            }
        }
        return Err(e);
    }

    // .env: APP_URL, and the database
    let env_path = path.join(".env");
    match crate::ops::artisan::read_env(&path) {
        None => warnings.push("the project has no .env file; copy .env.example and run php artisan key:generate".into()),
        Some(mut text) => {
            run.step("Setting APP_URL");
            text = crate::ops::artisan::set_env_value(&text, "APP_URL", &url);
            if req.database == "mysql" {
                if let Some((client, port)) = mysql_client(state) {
                    let db = name.replace('-', "_");
                    run.step(&format!("Creating the MySQL database {db}"));
                    let sql = format!("CREATE DATABASE IF NOT EXISTS `{db}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci");
                    match run.run(&mut mysql_cmd(&client, port, &sql)) {
                        Ok(true) => {
                            for (k, v) in [
                                ("DB_CONNECTION", "mysql".to_string()),
                                ("DB_HOST", "127.0.0.1".into()),
                                ("DB_PORT", port.to_string()),
                                ("DB_DATABASE", db.clone()),
                                ("DB_USERNAME", "root".into()),
                                ("DB_PASSWORD", String::new()),
                            ] {
                                text = set_env_uncomment(&text, k, &v);
                            }
                        }
                        Ok(false) => warnings.push(format!("the MySQL database {db} could not be created; the site uses SQLite")),
                        Err(e) => return Err(e),
                    }
                }
            }
            crate::util::fs::write_atomic(&env_path, text.as_bytes())?;
            if text.contains("DB_CONNECTION=mysql") && req.database == "mysql" {
                run.step("Running the migrations");
                let mut m = Command::new(&php_exe);
                m.args(["artisan", "migrate", "--force", "--no-interaction", "--no-ansi"]).current_dir(&path).env("PATH", &path_var);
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
            c.raw_arg(format!("/d /s /c \"npm {args}\"")).current_dir(&path).env("PATH", &path_var).env("NO_COLOR", "1").env("CI", "1");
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
    Ok(NewSiteReport { name, domain, path: win_path(&path), warnings, millis: started.elapsed().as_millis() as u64 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(level: &str, gates: &[&str]) -> NewSiteCheck {
        check("x", "X", level, "", gates)
    }

    #[test]
    fn names() {
        assert!(validate_name("my-app").is_ok());
        assert!(validate_name("app2").is_ok());
        assert!(validate_name("").is_err());
        assert!(validate_name("My App").is_err(), "must already be clean");
        assert!(validate_name("-x").is_err());
        assert!(validate_name("con").is_err() && validate_name("com1").is_err() && validate_name("lpt9").is_err());
        assert!(validate_name("company").is_ok() && validate_name("com").is_ok());
    }

    #[test]
    fn options_are_blocked_only_by_their_own_failures() {
        let checks = vec![c("fail", &["kit", "assets"]), c("fail", &["mysql"]), c("warn", &["laravel"])];
        assert!(blockers(&checks, "blank", "sqlite", false).is_empty());
        assert!(blockers(&checks, "laravel", "sqlite", false).is_empty(), "plain Laravel needs no Node");
        assert_eq!(blockers(&checks, "laravel", "sqlite", true).len(), 1, "building assets does");
        assert_eq!(blockers(&checks, "react", "sqlite", false).len(), 1, "kits always build");
        assert_eq!(blockers(&checks, "laravel", "mysql", false).len(), 1);
        assert!(blockers(&checks, "blank", "mysql", false).is_empty(), "blank sites have no database");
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
    fn uncomments_db_settings() {
        let env = "DB_CONNECTION=sqlite\r\n# DB_HOST=127.0.0.1\r\n# DB_DATABASE=laravel\r\n";
        let out = set_env_uncomment(env, "DB_CONNECTION", "mysql");
        let out = set_env_uncomment(&out, "DB_HOST", "127.0.0.1");
        let out = set_env_uncomment(&out, "DB_DATABASE", "my_app");
        let out = set_env_uncomment(&out, "DB_PASSWORD", "");
        assert_eq!(out, "DB_CONNECTION=mysql\r\nDB_HOST=127.0.0.1\r\nDB_DATABASE=my_app\r\nDB_PASSWORD=\r\n");
    }

    #[test]
    fn progress_redraws_keep_the_last_frame() {
        assert_eq!(clean_line(b"  - Downloading 10%\r  - Downloading 100%\r\n").as_deref(), Some("  - Downloading 100%"));
        assert_eq!(clean_line(b"\r\n"), None);
    }

    /// Live: real Laragon root, scratch home and sites folder. `cargo test live_new_site -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_new_site() {
        use crate::config::{AppPaths, KilnJson};
        let home = std::path::PathBuf::from(std::env::var("KILN_LIVE_HOME").unwrap());
        let www = home.join("www");
        std::fs::create_dir_all(&www).unwrap();
        let paths = AppPaths::from_home(home.clone(), false);
        let mut cfg = KilnJson { root: "C:\\laragon".into(), ..Default::default() };
        cfg.versions.insert("php".into(), "php-8.4.27-nts-Win32-vs17-x64".into());
        cfg.versions.insert("mysql".into(), std::env::var("KILN_LIVE_MYSQL").unwrap_or_default());
        cfg.prefs.sites_dir = www.to_string_lossy().into_owned();
        let state = AppState::new(paths, cfg);
        let env = preflight(&state);
        for c in &env.checks {
            println!("{:5} {:12} {:?} {} fix={:?}", c.level, c.label, c.gates, c.detail, c.fix);
        }
        println!("name: {:?}", check_name(&state, "kiln-live").detail);
        let template = std::env::var("KILN_LIVE_TEMPLATE").unwrap_or_else(|_| "blank".into());
        let db = std::env::var("KILN_LIVE_DB").unwrap_or_else(|_| "sqlite".into());
        let req = NewSiteRequest { name: "kiln-live".into(), template, database: db, build_assets: std::env::var("KILN_LIVE_ASSETS").is_ok() };
        if std::env::var("KILN_LIVE_CANCEL").is_ok() {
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
}
