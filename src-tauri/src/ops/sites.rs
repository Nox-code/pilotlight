//! Sites page orchestration: status, apply (vhosts + hosts + Apache restart), open a site, and
//! "open terminal" with the stack's PHP, Composer, MySQL and Node first on PATH.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use crate::error::{CmdError, CmdResult};
use crate::ops::{lifecycle, win_path};
use crate::sites::{self, hosts, Found};
use crate::state::AppState;
use crate::types::{Mode, Site, SitesApplyReport, SitesState};
use crate::{config, php};

/// The configured sites folder, `{root}\www` by default.
pub fn sites_dir(state: &AppState) -> PathBuf {
    let custom = state.cfg().prefs.sites_dir.trim().to_string();
    if custom.is_empty() {
        state.root().join("www")
    } else {
        PathBuf::from(custom)
    }
}

/// The configured TLD, or the default when the setting is not valid.
pub fn tld(state: &AppState) -> String {
    let t = state.cfg().prefs.sites_tld.trim().to_ascii_lowercase();
    if sites::validate_tld(&t).is_ok() {
        t
    } else {
        sites::DEFAULT_TLD.to_string()
    }
}

pub fn apache_port(state: &AppState) -> u16 {
    web_port(state)
}

/// `nginx` when the Sites page is set to Nginx, else `apache`.
pub fn web_server(state: &AppState) -> &'static str {
    // called often (once per service in some loops): read the one field, don't clone the config
    if state.with_cfg(|c| c.prefs.web_server == "nginx") {
        "nginx"
    } else {
        "apache"
    }
}

/// Display name of the active web server.
pub fn web_label(state: &AppState) -> &'static str {
    if web_server(state) == "nginx" {
        "Nginx"
    } else {
        "Apache"
    }
}

/// The active web server's HTTP port (from its manifest).
pub fn web_port(state: &AppState) -> u16 {
    let name = web_server(state);
    state
        .resolved()
        .into_iter()
        .find(|s| s.name == name)
        .and_then(|s| s.port)
        .unwrap_or(80)
}

fn web_main_config(state: &AppState) -> Option<PathBuf> {
    let name = web_server(state);
    state
        .resolved()
        .into_iter()
        .find(|s| s.name == name)
        .and_then(|s| s.main_config)
}

/// Whether the active web server's main config pulls in Pilotlight's site files.
fn include_status(state: &AppState) -> Option<crate::types::ApacheIncludeStatus> {
    let root = state.root();
    if web_server(state) == "nginx" {
        let main = web_main_config(state);
        let glob = sites::nginx::include_glob(&root);
        let included = main
            .as_ref()
            .and_then(|m| std::fs::read_to_string(m).ok())
            .is_some_and(|c| sites::nginx::includes(&c, &glob));
        return Some(crate::types::ApacheIncludeStatus {
            main_config: main.map(|m| m.to_string_lossy().into_owned()),
            include_path: glob,
            included,
        });
    }
    (state.mode() == Mode::Standalone).then(|| {
        php::apache_include::status(
            apache_main_config(state).as_deref(),
            &sites::standalone_include(&root),
        )
    })
}

/// Adds the include line for Pilotlight's site files to the active web server's main config
/// (backup first). Returns whether the file changed.
fn ensure_include(state: &AppState) -> CmdResult<bool> {
    let root = state.root();
    let main = web_main_config(state).ok_or_else(|| {
        CmdError::not_found(format!(
            "the {} manifest has no main_config",
            web_label(state)
        ))
    })?;
    if web_server(state) == "nginx" {
        let text = std::fs::read_to_string(&main)
            .map_err(|e| CmdError::Io(format!("cannot read {}: {e}", main.display())))?;
        let glob = sites::nginx::include_glob(&root);
        let new = sites::nginx::add_include(&text, &glob).ok_or_else(|| {
            CmdError::invalid(format!(
                "{} has no http {{ }} block to add the include to",
                main.display()
            ))
        })?;
        if new == text {
            return Ok(false);
        }
        crate::util::fs::backup_file(&main, &state.paths.backups)?;
        crate::util::fs::write_atomic(&main, new.as_bytes())?;
        return Ok(true);
    }
    if state.mode() != Mode::Standalone {
        return Ok(false); // Laragon's httpd.conf already includes sites-enabled
    }
    let (_, backup) = php::apache_include::ensure(
        &main,
        &sites::standalone_include(&root),
        &state.paths.backups,
    )?;
    Ok(backup.is_some())
}

/// Puts the include that loads mod_fcgid (Laragon's fcgid.conf, or the standalone
/// apache-php.conf) before the include of the site files in Apache's main config, backup first.
/// Apache reads `<IfModule fcgid_module>` in a pinned site's vhost as it parses the file, so with
/// the vhosts first a site's own PHP was silently ignored. Returns whether the file changed.
fn order_apache_includes(state: &AppState) -> CmdResult<bool> {
    if web_server(state) != "apache" {
        return Ok(false);
    }
    let Some(main) = apache_main_config(state) else {
        return Ok(false);
    };
    let root = state.root();
    let (php_conf, site_files) = if state.mode() == Mode::Laragon {
        (
            php::fcgid::fcgid_path(&root),
            php::apache_mode::laragon_sites_glob(&root),
        )
    } else {
        (
            php::apache_include::include_path(&root),
            sites::standalone_include(&root),
        )
    };
    let Ok(text) = std::fs::read_to_string(&main) else {
        return Ok(false);
    };
    let Some(new) = php::apache_mode::php_before_sites(&text, &php_conf, &site_files) else {
        return Ok(false);
    };
    crate::util::fs::backup_file(&main, &state.paths.backups)?;
    crate::util::fs::write_atomic(&main, new.as_bytes())?;
    log::info!(
        "{}: moved the PHP include above the site files so per-site PHP applies",
        main.display()
    );
    Ok(true)
}

/// Restarts the active web server if it is running.
fn restart_web_if_running(state: &AppState) -> CmdResult<bool> {
    let name = web_server(state);
    if state.supervisor.status(name).state == crate::types::ServiceState::Running {
        lifecycle::restart(state, name)?;
        return Ok(true);
    }
    Ok(false)
}

/// The sites Pilotlight sees right now.
pub fn found(state: &AppState) -> Vec<Found> {
    sites::scan(&sites_dir(state), &tld(state))
}

/// Pilotlight's own tools served as sites for this PC only: Adminer at `adminer.<tld>` once
/// `bindminer\index.php` exists. A site folder with the same name wins (the tool is left out).
/// Not in the Sites list, never shared.
pub fn tool_sites(state: &AppState, list: &[Found]) -> Vec<Found> {
    let dir = state.root().join("bin").join("adminer");
    if !dir.join("index.php").is_file() || !dir.join("adminer.php").is_file() {
        return Vec::new();
    }
    let domain = format!("adminer.{}", tld(state));
    if list.iter().any(|f| f.domain == domain) {
        return Vec::new();
    }
    vec![Found {
        name: "adminer".into(),
        domain,
        path: dir.clone(),
        doc_root: dir,
        laravel: false,
    }]
}

/// `http://adminer.<tld>[:port]/` when Adminer is served (see [`tool_sites`]).
pub fn adminer_url(state: &AppState) -> Option<String> {
    let t = tool_sites(state, &found(state)).into_iter().next()?;
    let port = web_port(state);
    Some(if port == 80 {
        format!("http://{}/", t.domain)
    } else {
        format!("http://{}:{port}/", t.domain)
    })
}

/// Log viewer sources of every Laravel site.
pub fn log_sources(state: &AppState) -> Vec<crate::types::LogSource> {
    found(state)
        .iter()
        .filter(|s| s.laravel)
        .flat_map(sites::laravel_logs)
        .collect()
}

/// The PHP folder a site is pinned to, when that folder still has php-cgi.exe.
pub fn site_php_dir(state: &AppState, name: &str) -> Option<PathBuf> {
    let folder = state.cfg().sites_php.get(name).cloned()?;
    let dir = php::discover::php_root(&state.root()).join(folder);
    dir.join("php-cgi.exe").is_file().then_some(dir)
}

/// Pilotlight's CA when HTTPS is on (created on first use).
pub fn https_ca(state: &AppState) -> Option<sites::certs::Ca> {
    if !state.cfg().prefs.sites_https {
        return None;
    }
    sites::certs::ensure_ca(&state.paths.home, &tld(state))
        .map_err(|e| log::error!("cannot make the HTTPS CA: {e}"))
        .ok()
}

fn desired(state: &AppState, list: &[Found]) -> (PathBuf, Vec<(String, String)>) {
    let (root, mode) = (state.root(), state.mode());
    let dir = sites::vhost_dir(&root, mode);
    let php_of = |name: &str| site_php_dir(state, name);
    let ca = https_ca(state);
    let laragon_ssl = (
        root.join("etc/ssl/laragon.crt"),
        root.join("etc/ssl/laragon.key"),
    );
    let ssl_of = |f: &Found| match &ca {
        Some(ca) => sites::certs::site_cert(ca, &f.domain)
            .map_err(|e| log::error!("cannot make the certificate for {}: {e}", f.domain))
            .ok(),
        None => (mode == Mode::Laragon && laragon_ssl.0.is_file() && laragon_ssl.1.is_file())
            .then(|| laragon_ssl.clone()),
    };
    if web_server(state) == "nginx" {
        // Nginx: every site gets a server block; a pinned site's PHP goes to its version's upstream
        let ssl_nginx = |f: &Found| {
            ca.as_ref().and_then(|ca| {
                sites::certs::site_cert(ca, &f.domain)
                    .map_err(|e| log::error!("cannot make the certificate for {}: {e}", f.domain))
                    .ok()
            })
        };
        let pins = state.cfg().sites_php;
        let pinned_of = |f: &Found| pins.get(&f.name).cloned();
        let mut want = sites::nginx::desired(
            list,
            &sites_dir(state),
            web_port(state),
            &ssl_nginx,
            &crate::ops::php_pool::upstreams(state),
            &pinned_of,
        );
        for t in tool_sites(state, list) {
            want.push((
                sites::vhost_file_name(&t.domain),
                sites::nginx::render_tool(&t.domain, &t.doc_root, web_port(state)),
            ));
        }
        return (sites::nginx::conf_dir(&root), want);
    }
    // Laragon already serves the sites it made vhosts for: only add ours when the site needs its
    // own PHP or Pilotlight's certificates (ours sorts first, so it wins)
    let todo: Vec<Found> = list
        .iter()
        .filter(|f| {
            !(mode == Mode::Laragon && dir.join(format!("auto.{}.conf", f.domain)).is_file())
                || php_of(&f.name).is_some()
                || ca.is_some()
        })
        .cloned()
        .collect();
    let mut want = sites::desired_vhosts(
        &todo,
        mode,
        &sites_dir(state),
        apache_port(state),
        &php_of,
        &ssl_of,
    );
    if mode == Mode::Standalone && ca.is_some() && !todo.is_empty() {
        let listen = !apache_main_config(state)
            .and_then(|m| std::fs::read_to_string(m).ok())
            .is_some_and(|c| sites::listens_443(&c));
        want.insert(
            0,
            (
                sites::SSL_BASE_FILE.to_string(),
                sites::render_ssl_base(listen),
            ),
        );
    }
    let tools = tool_sites(state, list);
    // without a site, a tool's vhost would be the first one and so answer http://localhost
    if mode == Mode::Standalone && todo.is_empty() && !tools.is_empty() {
        want.insert(
            0,
            (
                sites::DEFAULT_VHOST_FILE.to_string(),
                sites::render_default(&sites_dir(state), apache_port(state)),
            ),
        );
    }
    for t in tools {
        want.push((
            sites::vhost_file_name(&t.domain),
            sites::render_tool_vhost(&t.domain, &t.doc_root, apache_port(state)),
        ));
    }
    (dir, want)
}

/// Writes the site files the current settings call for and restarts the web server if it is
/// running and something changed.
pub fn sync_vhosts(state: &AppState) -> CmdResult<()> {
    let list = found(state);
    let (vdir, want) = desired(state, &list);
    let plan = sites::plan_vhosts(&vdir, &want);
    sites::apply_plan(&vdir, &plan).map_err(|e| {
        CmdError::Io(format!(
            "cannot write site files in {}: {e}",
            vdir.display()
        ))
    })?;
    let reordered = order_apache_includes(state).unwrap_or_else(|e| {
        log::warn!("could not reorder the Apache includes: {e}");
        false
    });
    if !plan.is_empty() || reordered {
        restart_web_if_running(state)?;
    }
    Ok(())
}

/// Switches the sites between Apache and Nginx: stops the old side if it runs, saves the
/// choice, writes the new side's site files and include line, and starts the new side when
/// the old one was running. The hosts file is unchanged (same domains).
pub fn set_web_server(state: &AppState, choice: &str) -> CmdResult<(SitesState, Vec<String>)> {
    if !crate::services::manifest::WEB_SERVERS.contains(&choice) {
        return Err(CmdError::invalid(format!("unknown web server: {choice}")));
    }
    if web_server(state) == choice {
        return Ok((status(state), Vec::new()));
    }
    let new_side: &[&str] = if choice == "nginx" {
        &["php-fcgi", "nginx"]
    } else {
        &["apache"]
    };
    let missing: Vec<&str> = new_side
        .iter()
        .copied()
        .filter(|n| state.service(n).is_err())
        .collect();
    if let Some(n) = missing.first() {
        let what = if *n == "php-fcgi" {
            "PHP (install one on the Setup page)".to_string()
        } else {
            format!("{n} (install it on the Setup page)")
        };
        return Err(CmdError::not_found(format!(
            "cannot switch: {} is not available. Missing: {what}",
            if choice == "nginx" { "Nginx" } else { "Apache" }
        )));
    }
    let old_side: Vec<String> = state
        .entries()
        .iter()
        .filter(|e| {
            e.info.enabled
                && (e.info.name == "apache"
                    || crate::services::manifest::NGINX_SIDE.contains(&e.info.name.as_str()))
        })
        .map(|e| e.info.name.clone())
        .collect();
    let was_running = old_side
        .iter()
        .any(|n| state.supervisor.status(n).state != crate::types::ServiceState::Stopped);
    for n in old_side.iter().rev() {
        if state.supervisor.status(n).state != crate::types::ServiceState::Stopped {
            lifecycle::stop(state, n)?;
        }
    }
    {
        let mut cfg = state.cfg_mut();
        let before = std::mem::replace(&mut cfg.prefs.web_server, choice.to_string());
        if let Err(e) = config::save(&state.paths, &cfg) {
            cfg.prefs.web_server = before;
            return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
        }
    }
    state.reload();
    let mut warnings = Vec::new();
    let list = found(state);
    let (vdir, want) = desired(state, &list);
    let plan = sites::plan_vhosts(&vdir, &want);
    if let Err(e) = sites::apply_plan(&vdir, &plan) {
        warnings.push(format!(
            "could not write site files in {}: {e}",
            vdir.display()
        ));
    }
    if let Err(e) = ensure_include(state) {
        warnings.push(format!("could not add the include line: {e}"));
    }
    if let Err(e) = order_apache_includes(state) {
        warnings.push(format!("could not reorder the Apache includes: {e}"));
    }
    if was_running {
        for n in new_side {
            if let Err(e) = lifecycle::start(state, n) {
                warnings.push(format!("{n} did not start: {e}"));
            }
        }
    }
    Ok((status(state), warnings))
}

/// Turns HTTPS for sites on (creates the CA, asks Windows to trust it, writes :443 vhosts) or off.
pub fn set_https(state: &AppState, on: bool) -> CmdResult<SitesState> {
    if on {
        let ca = sites::certs::ensure_ca(&state.paths.home, &tld(state))?;
        if !sites::certs::is_trusted(&ca) {
            sites::certs::trust(&ca)?;
        }
    }
    {
        let mut cfg = state.cfg_mut();
        cfg.prefs.sites_https = on;
        if let Err(e) = config::save(&state.paths, &cfg) {
            cfg.prefs.sites_https = !on;
            return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
        }
    }
    sync_vhosts(state)?;
    Ok(status(state))
}

/// Removes Pilotlight's CA from the Windows store (HTTPS is switched off first).
pub fn untrust_ca(state: &AppState) -> CmdResult<SitesState> {
    if let Ok(ca) = sites::certs::ensure_ca(&state.paths.home, &tld(state)) {
        sites::certs::untrust(&ca)?;
    }
    set_https(state, false)
}

/// `https://` when HTTPS is on, else `http://`.
pub fn scheme(state: &AppState) -> &'static str {
    if state.cfg().prefs.sites_https {
        "https"
    } else {
        "http"
    }
}

fn apache_main_config(state: &AppState) -> Option<PathBuf> {
    state
        .resolved()
        .into_iter()
        .find(|s| s.name == "apache")
        .and_then(|s| s.main_config)
}

pub fn status(state: &AppState) -> SitesState {
    let mode = state.mode();
    let dir = sites_dir(state);
    let list = found(state);
    let (vdir, want) = desired(state, &list);
    let plan = sites::plan_vhosts(&vdir, &want);
    let hosts_text = std::fs::read(hosts::hosts_path())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let mapped = hosts::mapped(&hosts_text);
    let include = include_status(state);
    let nginx = web_server(state) == "nginx";
    let sites = list
        .iter()
        .map(|f| {
            let file = vdir.join(sites::vhost_file_name(&f.domain));
            let ours_current = !plan.write.iter().any(|(p, _)| *p == file) && file.is_file();
            let pinned = state.cfg().sites_php.get(&f.name).cloned();
            let app_url = if f.laravel {
                crate::ops::artisan::read_env(&f.path)
                    .and_then(|t| crate::ops::artisan::env_value(&t, "APP_URL"))
            } else {
                None
            };
            let laragons = !nginx
                && pinned.is_none()
                && mode == Mode::Laragon
                && vdir.join(format!("auto.{}.conf", f.domain)).is_file();
            Site {
                name: f.name.clone(),
                domain: f.domain.clone(),
                path: win_path(&f.path),
                doc_root: win_path(&f.doc_root),
                laravel: f.laravel,
                logs: {
                    let mut l = if f.laravel {
                        sites::laravel_logs(f)
                    } else {
                        Vec::new()
                    };
                    l.extend(
                        crate::ops::site_procs::list(state, &f.name)
                            .into_iter()
                            .map(|p| p.log),
                    );
                    l
                },
                procs: crate::ops::site_procs::list(state, &f.name),
                app_url: app_url.clone(),
                app_url_ok: app_url
                    .as_deref()
                    .is_some_and(|u| crate::ops::artisan::app_url_matches(u, &f.domain)),
                vhost: ours_current || laragons,
                hosts: mapped.contains(&f.domain),
                php: pinned,
            }
        })
        .collect::<Vec<_>>();
    let mut hosts_missing: Vec<String> = sites
        .iter()
        .filter(|s| !s.hosts)
        .map(|s| s.domain.clone())
        .collect();
    hosts_missing.extend(
        tool_sites(state, &list)
            .into_iter()
            .map(|t| t.domain)
            .filter(|d| !mapped.contains(d)),
    );
    let https = state.cfg().prefs.sites_https;
    let ca_trusted = if https {
        https_ca(state).map(|ca| sites::certs::is_trusted(&ca))
    } else {
        None
    };
    SitesState {
        https,
        ca_trusted,
        tld: tld(state),
        dir: win_path(&dir),
        dir_exists: dir.is_dir(),
        vhost_dir: win_path(&vdir),
        pending: plan.write.len() + plan.remove.len(),
        hosts_missing,
        include,
        has_apache: state.resolved().iter().any(|s| s.name == web_server(state)),
        web_server: web_server(state).to_string(),
        has_nginx: state.resolved().iter().any(|s| s.name == "nginx"),
        has_apache_server: state.resolved().iter().any(|s| s.name == "apache"),
        sites,
        broken: sites::scan_broken(&dir)
            .into_iter()
            .map(|b| crate::types::BrokenSite {
                folder: b.folder,
                path: win_path(&b.path),
                target: b.target.as_deref().map(win_path),
                reason: b.reason,
            })
            .collect(),
    }
}

/// Writes vhosts, updates the hosts block (UAC prompt only when it changes), adds the standalone
/// Include line, and restarts Apache when it is running and its config changed. Hosts problems
/// are warnings: the vhosts are still written.
pub fn apply(state: &AppState) -> CmdResult<SitesApplyReport> {
    let root = state.root();
    if !config::validate_root(&root) {
        return Err(CmdError::invalid(
            "the root folder is not configured; choose it in Settings",
        ));
    }
    let label = web_label(state);
    if !state.resolved().iter().any(|s| s.name == web_server(state)) {
        return Err(CmdError::invalid(format!(
            "Sites are served by {label}, and {label} is not installed or configured"
        )));
    }
    let list = found(state);
    let (vdir, want) = desired(state, &list);
    let plan = sites::plan_vhosts(&vdir, &want);
    sites::apply_plan(&vdir, &plan).map_err(|e| {
        CmdError::Io(format!(
            "cannot write site files in {}: {e}",
            vdir.display()
        ))
    })?;
    let mut warnings = Vec::new();
    let mut config_changed = !plan.is_empty();

    // Apache in standalone mode only needs the line once there are sites; Nginx always does
    // (its default server comes from Pilotlight's folder too)
    let tools = tool_sites(state, &list);
    if web_server(state) == "nginx"
        || (state.mode() == Mode::Standalone && !(list.is_empty() && tools.is_empty()))
    {
        match ensure_include(state) {
            Ok(changed) => config_changed |= changed,
            Err(e) => warnings.push(format!("could not add the include line: {e}")),
        }
    }
    match order_apache_includes(state) {
        Ok(changed) => config_changed |= changed,
        Err(e) => warnings.push(format!("could not reorder the Apache includes: {e}")),
    }

    let hosts_path = hosts::hosts_path();
    let current = std::fs::read(&hosts_path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let domains: Vec<String> = list
        .iter()
        .chain(&tools)
        .map(|s| s.domain.clone())
        .collect();
    let wanted = hosts::render(&current, &domains);
    let mut hosts_updated = false;
    if wanted != current {
        match hosts::write_elevated(&wanted, &state.paths.home, &state.paths.backups) {
            Ok(()) => hosts_updated = true,
            Err(CmdError::Cancelled(_)) => warnings
                .push("the hosts file was not updated (the Windows prompt was declined)".into()),
            Err(e) => warnings.push(format!("the hosts file was not updated: {e}")),
        }
    }

    let mut apache_restarted = false;
    if config_changed {
        match restart_web_if_running(state) {
            Ok(r) => apache_restarted = r,
            Err(e) => warnings.push(format!("{label} did not restart: {e}")),
        }
    }

    Ok(SitesApplyReport {
        written: plan.write.len(),
        removed: plan.remove.len(),
        hosts_updated,
        apache_restarted,
        warnings,
        state: status(state),
    })
}

/// Pins a site to a PHP folder (`None` = follow the stack's PHP), rewrites its vhost and
/// restarts the web server when it is running. Under Nginx the PHP pool changes too (a
/// pinned version gets its own processes), so php-fcgi restarts first. The hosts file is not
/// touched.
pub fn set_php(state: &AppState, name: &str, folder: Option<&str>) -> CmdResult<SitesState> {
    let site = found(state)
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| CmdError::not_found(format!("no site named {name}")))?;
    if let Some(f) = folder {
        crate::ops::switch_php::validate_folder(&state.root(), f)?;
    }
    {
        let mut cfg = state.cfg_mut();
        let before = cfg.sites_php.clone();
        match folder {
            Some(f) => cfg.sites_php.insert(site.name.clone(), f.to_string()),
            None => cfg.sites_php.remove(&site.name),
        };
        if let Err(e) = config::save(&state.paths, &cfg) {
            cfg.sites_php = before;
            return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
        }
    }
    state.reload(); // the PHP pool follows the pins
    crate::ops::php_pool::restart_if_running(state)?;
    sync_vhosts(state)?;
    Ok(status(state))
}

/// Opens `http://<domain>` of a site Pilotlight found (no free-form URLs).
pub fn open(state: &AppState, name: &str) -> CmdResult<()> {
    let site = found(state)
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| CmdError::not_found(format!("no site named {name}")))?;
    let port = apache_port(state);
    let url = if scheme(state) == "https" {
        format!("https://{}/", site.domain)
    } else if port == 80 {
        format!("http://{}/", site.domain)
    } else {
        format!("http://{}:{port}/", site.domain)
    };
    let explorer = std::env::var_os("SystemRoot")
        .map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from)
        .join("explorer.exe");
    let mut c = std::process::Command::new(explorer);
    c.arg(&url);
    if crate::util::sandbox::intercept(&c) {
        return Ok(());
    }
    c.spawn()
        .map_err(|e| CmdError::win32(format!("cannot open {url}: {e}")))?;
    Ok(())
}

/// Stack folders to put first on a terminal's PATH (pure apart from `exists`).
pub fn stack_path_dirs(
    root: &Path,
    versions: &std::collections::BTreeMap<String, String>,
    exists: &dyn Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let bin = root.join("bin");
    let mut dirs = Vec::new();
    if let Some(v) = versions.get("php") {
        dirs.push(bin.join("php").join(v));
    }
    dirs.push(bin.join("composer"));
    if let Some(v) = versions.get("mysql") {
        dirs.push(bin.join("mysql").join(v).join("bin"));
    }
    dirs.push(bin.join("git").join("cmd"));
    dirs.push(bin.join("yarn").join("bin"));
    dirs.into_iter().filter(|d| exists(d)).collect()
}

/// PATH for a terminal or site process working in `cwd`: the PHP to use (the site's pinned one
/// when `cwd` is inside a site, else the stack's) and the stack tools first, other PHP folders
/// removed, then the PATH a new terminal would get (so tools installed since Pilotlight started are
/// found). Node follows the Setup page's choice. Also returns that PHP's version for titles.
pub fn stack_path(state: &AppState, cwd: &Path) -> (String, String) {
    let root = state.root();
    let mut versions = state.cfg().versions;
    if let Some(site) = found(state).into_iter().find(|s| {
        crate::util::paths::is_under_or_same(&cwd.to_string_lossy(), &s.path.to_string_lossy())
    }) {
        if let Some(f) = state.cfg().sites_php.get(&site.name).cloned() {
            versions.insert("php".into(), f);
        }
    }
    let mut first = stack_path_dirs(&root, &versions, &|p| p.is_dir());
    if let Some(n) = crate::install::node_dir(state) {
        first.push(n);
    }
    let base = crate::env::fresh::path();
    let php_root = win_path(&php::discover::php_root(&root));
    let base = match first
        .first()
        .filter(|d| d.starts_with(php::discover::php_root(&root)))
    {
        Some(php_dir) => {
            crate::env::path_edit::set_php_entry(&base, &php_root, &win_path(php_dir)).value
        }
        None => base,
    };
    let path = first
        .iter()
        .map(|d| win_path(d))
        .chain(std::iter::once(base))
        .collect::<Vec<_>>()
        .join(";");
    let label = versions
        .get("php")
        .map(|v| php::discover::parse_version(v))
        .unwrap_or_else(|| "none".into());
    (path, label)
}

/// The terminal programs Pilotlight can open.
pub const TERMINALS: &[&str] = &["powershell", "pwsh", "cmd"];

fn find_on_path(exe: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(exe))
        .find(|p| p.is_file())
}

/// Opens a new console in `cwd` (default: the sites folder, else the root) with the selected PHP
/// and the stack tools first on PATH. Other PHP folders are taken off PATH for that window.
pub fn open_terminal(state: &AppState, cwd: Option<&str>) -> CmdResult<()> {
    let root = state.root();
    let cwd = match cwd.map(str::trim).filter(|c| !c.is_empty()) {
        Some(c) => {
            let p = PathBuf::from(c);
            if !p.is_dir() {
                return Err(CmdError::not_found(format!("{c} is not a folder")));
            }
            p
        }
        None => Some(sites_dir(state))
            .filter(|d| d.is_dir())
            .unwrap_or_else(|| root.clone()),
    };
    let cfg = state.cfg();
    let (path, php_label) = stack_path(state, &cwd);
    // the label comes from a folder name; keep cmd's `title` and PowerShell's '...' from reading
    // anything in it as syntax (&, |, ', ^ ...)
    let title: String = format!("Pilotlight: PHP {php_label}")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || " .:-_()".contains(*c))
        .collect();
    let sys = crate::util::win::system_dir();
    let mut cmd = match cfg.prefs.terminal.as_str() {
        "cmd" => {
            let mut c = std::process::Command::new(sys.join("cmd.exe"));
            c.raw_arg(format!("/k title {title}"));
            c
        }
        other => {
            let exe = if other == "pwsh" {
                find_on_path("pwsh.exe")
                    .or_else(|| Some(PathBuf::from("C:\\Program Files\\PowerShell\\7\\pwsh.exe")).filter(|p| p.is_file()))
                    .ok_or_else(|| CmdError::not_found("PowerShell 7 (pwsh.exe) is not installed; pick Windows PowerShell in Settings"))?
            } else {
                sys.join("WindowsPowerShell")
                    .join("v1.0")
                    .join("powershell.exe")
            };
            let mut c = std::process::Command::new(exe);
            c.args([
                "-NoLogo",
                "-NoExit",
                "-Command",
                &format!("$Host.UI.RawUI.WindowTitle = '{title}'"),
            ]);
            c
        }
    };
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    cmd.current_dir(&cwd)
        .env("PATH", path)
        .creation_flags(CREATE_NEW_CONSOLE);
    if crate::util::sandbox::intercept(&cmd) {
        return Ok(());
    }
    cmd.spawn()
        .map_err(|e| CmdError::win32(format!("cannot open a terminal: {e}")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn terminal_path_puts_selected_php_first_and_skips_missing_tools() {
        let mut v = BTreeMap::new();
        v.insert("php".to_string(), "php-8.4.8".to_string());
        v.insert("mysql".to_string(), "mysql-8.3.0".to_string());
        let root = Path::new("C:/l");
        let all = stack_path_dirs(root, &v, &|_| true);
        assert_eq!(all[0], root.join("bin/php/php-8.4.8"));
        assert!(
            all.contains(&root.join("bin/mysql/mysql-8.3.0/bin"))
                && all.contains(&root.join("bin/composer"))
        );
        let none = stack_path_dirs(root, &v, &|p| p.ends_with("composer"));
        assert_eq!(none, [root.join("bin/composer")]);
    }
}
