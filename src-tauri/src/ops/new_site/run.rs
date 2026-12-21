//! Creating the site: the step runner (streamed output, cancel, timeouts) and `create`.

use super::*;

pub(super) struct Runner<'a> {
    pub(super) emit: &'a dyn Fn(NewSiteProgress),
    pub(super) log: Option<std::fs::File>,
    /// Lines starting with this go to the log file only (an older composer.phar on a newer PHP
    /// prints pages of deprecation notices).
    pub(super) quiet: Option<&'static str>,
}

impl Runner<'_> {
    pub(super) fn step(&mut self, s: &str) {
        self.line(&format!("==> {s}"));
        (self.emit)(NewSiteProgress {
            step: Some(s.to_string()),
            line: None,
        });
    }

    pub(super) fn line(&mut self, l: &str) {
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
    pub(super) fn run(&mut self, cmd: &mut Command) -> CmdResult<bool> {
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

pub(super) struct RunningGuard;
impl Drop for RunningGuard {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

pub(super) const BLANK_INDEX: &str = r#"<?php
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

pub(super) fn remove_half_made(run: &mut Runner, path: &Path) {
    if path.exists() {
        run.line("Removing the half-made folder...");
        if let Err(err) = std::fs::remove_dir_all(path) {
            run.line(&format!("Could not remove {}: {err}", win_path(path)));
        }
    }
}

/// After `composer create-project` for Symfony or any package: an Apache `.htaccess` when the
/// web root has a front controller and none, and APP_URL when it is a Laravel-style app.
pub(super) fn finish_composer_project(
    run: &mut Runner,
    path: &Path,
    url: &str,
    warnings: &mut Vec<String>,
) {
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
