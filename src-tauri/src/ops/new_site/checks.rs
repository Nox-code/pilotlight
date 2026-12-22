//! Before creating a site: name checks, which tools a template needs, and the preflight
//! of PHP, its extensions, Composer, Node and Packagist.

use super::*;

pub(super) fn check(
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
        .stderr(Stdio::piped());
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
    let (ok, text) = capture(
        crate::util::cmd::background(php_exe).arg("-m"),
        Duration::from_secs(10),
    )?;
    ok.then(|| {
        text.lines()
            .map(|l| l.trim().to_ascii_lowercase())
            .filter(|l| !l.is_empty() && !l.starts_with('['))
            .collect()
    })
}

/// `composer.phar`: Laragon's, else the first one on PATH (next to a composer.bat).
pub(super) fn find_composer(state: &AppState, path_var: &str) -> Option<PathBuf> {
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

pub(super) fn find_in(path_var: &str, exe: &str) -> Option<PathBuf> {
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

pub(super) fn packagist_reachable() -> bool {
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
            let v = capture(
                crate::util::cmd::background(n).arg("--version"),
                Duration::from_secs(10),
            )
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
