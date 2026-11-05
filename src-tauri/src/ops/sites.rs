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
    state.resolved().into_iter().find(|s| s.name == "apache").and_then(|s| s.port).unwrap_or(80)
}

/// The sites Kiln sees right now.
pub fn found(state: &AppState) -> Vec<Found> {
    sites::scan(&sites_dir(state), &tld(state))
}

/// Log viewer sources of every Laravel site.
pub fn log_sources(state: &AppState) -> Vec<crate::types::LogSource> {
    found(state).iter().filter(|s| s.laravel).flat_map(sites::laravel_logs).collect()
}

/// The PHP folder a site is pinned to, when that folder still has php-cgi.exe.
pub fn site_php_dir(state: &AppState, name: &str) -> Option<PathBuf> {
    let folder = state.cfg().sites_php.get(name).cloned()?;
    let dir = php::discover::php_root(&state.root()).join(folder);
    dir.join("php-cgi.exe").is_file().then_some(dir)
}

/// Kiln's CA when HTTPS is on (created on first use).
pub fn https_ca(state: &AppState) -> Option<sites::certs::Ca> {
    if !state.cfg().prefs.sites_https {
        return None;
    }
    sites::certs::ensure_ca(&state.paths.home, &tld(state)).map_err(|e| eprintln!("kiln: {e}")).ok()
}

fn desired(state: &AppState, list: &[Found]) -> (PathBuf, Vec<(String, String)>) {
    let (root, mode) = (state.root(), state.mode());
    let dir = sites::vhost_dir(&root, mode);
    let php_of = |name: &str| site_php_dir(state, name);
    let ca = https_ca(state);
    let laragon_ssl = (root.join("etc/ssl/laragon.crt"), root.join("etc/ssl/laragon.key"));
    let ssl_of = |f: &Found| match &ca {
        Some(ca) => sites::certs::site_cert(ca, &f.domain).map_err(|e| eprintln!("kiln: {e}")).ok(),
        None => (mode == Mode::Laragon && laragon_ssl.0.is_file() && laragon_ssl.1.is_file()).then(|| laragon_ssl.clone()),
    };
    // Laragon already serves the sites it made vhosts for: only add ours when the site needs its
    // own PHP or Kiln's certificates (ours sorts first, so it wins)
    let todo: Vec<Found> = list
        .iter()
        .filter(|f| !(mode == Mode::Laragon && dir.join(format!("auto.{}.conf", f.domain)).is_file()) || php_of(&f.name).is_some() || ca.is_some())
        .cloned()
        .collect();
    let mut want = sites::desired_vhosts(&todo, mode, &sites_dir(state), apache_port(state), &php_of, &ssl_of);
    if mode == Mode::Standalone && ca.is_some() && !todo.is_empty() {
        let listen = !apache_main_config(state).and_then(|m| std::fs::read_to_string(m).ok()).is_some_and(|c| sites::listens_443(&c));
        want.insert(0, (sites::SSL_BASE_FILE.to_string(), sites::render_ssl_base(listen)));
    }
    (dir, want)
}

/// Writes the vhost files the current settings call for and restarts Apache if it is running
/// and something changed.
fn sync_vhosts(state: &AppState) -> CmdResult<()> {
    let list = found(state);
    let (vdir, want) = desired(state, &list);
    let plan = sites::plan_vhosts(&vdir, &want);
    sites::apply_plan(&vdir, &plan).map_err(|e| CmdError::Io(format!("cannot write vhosts in {}: {e}", vdir.display())))?;
    if !plan.is_empty() && state.supervisor.status("apache").state == crate::types::ServiceState::Running {
        lifecycle::restart(state, "apache")?;
    }
    Ok(())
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
            return Err(CmdError::Io(format!("cannot save kiln.json: {e}")));
        }
    }
    sync_vhosts(state)?;
    Ok(status(state))
}

/// Removes Kiln's CA from the Windows store (HTTPS is switched off first).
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
    state.resolved().into_iter().find(|s| s.name == "apache").and_then(|s| s.main_config)
}

pub fn status(state: &AppState) -> SitesState {
    let (root, mode) = (state.root(), state.mode());
    let dir = sites_dir(state);
    let list = found(state);
    let (vdir, want) = desired(state, &list);
    let plan = sites::plan_vhosts(&vdir, &want);
    let hosts_text = std::fs::read(hosts::hosts_path()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let mapped = hosts::mapped(&hosts_text);
    let include = (mode == Mode::Standalone).then(|| {
        php::apache_include::status(apache_main_config(state).as_deref(), &sites::standalone_include(&root))
    });
    let sites = list
        .iter()
        .map(|f| {
            let file = vdir.join(sites::vhost_file_name(&f.domain));
            let ours_current = !plan.write.iter().any(|(p, _)| *p == file) && file.is_file();
            let pinned = state.cfg().sites_php.get(&f.name).cloned();
            let app_url = if f.laravel {
                crate::ops::artisan::read_env(&f.path).and_then(|t| crate::ops::artisan::env_value(&t, "APP_URL"))
            } else {
                None
            };
            let laragons = pinned.is_none() && mode == Mode::Laragon && vdir.join(format!("auto.{}.conf", f.domain)).is_file();
            Site {
                name: f.name.clone(),
                domain: f.domain.clone(),
                path: win_path(&f.path),
                doc_root: win_path(&f.doc_root),
                laravel: f.laravel,
                logs: {
                    let mut l = if f.laravel { sites::laravel_logs(f) } else { Vec::new() };
                    l.extend(crate::ops::site_procs::list(state, &f.name).into_iter().map(|p| p.log));
                    l
                },
                procs: crate::ops::site_procs::list(state, &f.name),
                app_url: app_url.clone(),
                app_url_ok: app_url.as_deref().is_some_and(|u| crate::ops::artisan::app_url_matches(u, &f.domain)),
                vhost: ours_current || laragons,
                hosts: mapped.contains(&f.domain),
                php: pinned,
            }
        })
        .collect::<Vec<_>>();
    let hosts_missing = sites.iter().filter(|s| !s.hosts).map(|s| s.domain.clone()).collect();
    let https = state.cfg().prefs.sites_https;
    let ca_trusted = if https { https_ca(state).map(|ca| sites::certs::is_trusted(&ca)) } else { None };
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
        has_apache: state.resolved().iter().any(|s| s.name == "apache"),
        sites,
    }
}

/// Writes vhosts, updates the hosts block (UAC prompt only when it changes), adds the standalone
/// Include line, and restarts Apache when it is running and its config changed. Hosts problems
/// are warnings: the vhosts are still written.
pub fn apply(state: &AppState) -> CmdResult<SitesApplyReport> {
    let root = state.root();
    if !config::validate_root(&root) {
        return Err(CmdError::invalid("the root folder is not configured; choose it in Settings"));
    }
    if !state.resolved().iter().any(|s| s.name == "apache") {
        return Err(CmdError::invalid("Sites are served by Apache, and no Apache service is configured"));
    }
    let list = found(state);
    let (vdir, want) = desired(state, &list);
    let plan = sites::plan_vhosts(&vdir, &want);
    sites::apply_plan(&vdir, &plan).map_err(|e| CmdError::Io(format!("cannot write vhosts in {}: {e}", vdir.display())))?;
    let mut warnings = Vec::new();
    let mut config_changed = !plan.is_empty();

    if state.mode() == Mode::Standalone && !list.is_empty() {
        match apache_main_config(state) {
            Some(main) => match php::apache_include::ensure(&main, &sites::standalone_include(&root), &state.paths.backups) {
                Ok((_, backup)) => config_changed |= backup.is_some(),
                Err(e) => warnings.push(format!("could not add the sites Include line: {e}")),
            },
            None => warnings.push("the Apache manifest has no main_config, so the sites Include line was not added".into()),
        }
    }

    let hosts_path = hosts::hosts_path();
    let current = std::fs::read(&hosts_path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let domains: Vec<String> = list.iter().map(|s| s.domain.clone()).collect();
    let wanted = hosts::render(&current, &domains);
    let mut hosts_updated = false;
    if wanted != current {
        match hosts::write_elevated(&wanted, &state.paths.home, &state.paths.backups) {
            Ok(()) => hosts_updated = true,
            Err(CmdError::Cancelled(_)) => warnings.push("the hosts file was not updated (the Windows prompt was declined)".into()),
            Err(e) => warnings.push(format!("the hosts file was not updated: {e}")),
        }
    }

    let mut apache_restarted = false;
    if config_changed && state.supervisor.status("apache").state == crate::types::ServiceState::Running {
        match lifecycle::restart(state, "apache") {
            Ok(_) => apache_restarted = true,
            Err(e) => warnings.push(format!("Apache did not restart: {e}")),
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
/// restarts Apache when it is running. The hosts file is not touched.
pub fn set_php(state: &AppState, name: &str, folder: Option<&str>) -> CmdResult<SitesState> {
    let site = found(state).into_iter().find(|s| s.name == name).ok_or_else(|| CmdError::not_found(format!("no site named {name}")))?;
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
            return Err(CmdError::Io(format!("cannot save kiln.json: {e}")));
        }
    }
    sync_vhosts(state)?;
    Ok(status(state))
}

/// Opens `http://<domain>` of a site Kiln found (no free-form URLs).
pub fn open(state: &AppState, name: &str) -> CmdResult<()> {
    let site = found(state).into_iter().find(|s| s.name == name).ok_or_else(|| CmdError::not_found(format!("no site named {name}")))?;
    let port = apache_port(state);
    let url = if scheme(state) == "https" {
        format!("https://{}/", site.domain)
    } else if port == 80 {
        format!("http://{}/", site.domain)
    } else {
        format!("http://{}:{port}/", site.domain)
    };
    let explorer = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from).join("explorer.exe");
    std::process::Command::new(explorer).arg(&url).spawn().map_err(|e| CmdError::win32(format!("cannot open {url}: {e}")))?;
    Ok(())
}

/// Stack folders to put first on a terminal's PATH (pure apart from `exists`).
pub fn stack_path_dirs(root: &Path, versions: &std::collections::BTreeMap<String, String>, exists: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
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

/// Node lives in `bin\nodejs\<version>` in Laragon: the newest folder with node.exe.
fn node_dir(root: &Path) -> Option<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(root.join("bin").join("nodejs")).ok()?.flatten().map(|e| e.path()).filter(|p| p.join("node.exe").is_file()).collect();
    v.sort();
    v.pop()
}

/// PATH for a terminal or site process working in `cwd`: the PHP to use (the site's pinned one
/// when `cwd` is inside a site, else the stack's) and the stack tools first, other PHP folders
/// removed, then Kiln's own PATH. Also returns that PHP's version for titles.
pub fn stack_path(state: &AppState, cwd: &Path) -> (String, String) {
    let root = state.root();
    let mut versions = state.cfg().versions;
    if let Some(site) = found(state).into_iter().find(|s| crate::util::paths::is_under_or_same(&cwd.to_string_lossy(), &s.path.to_string_lossy())) {
        if let Some(f) = state.cfg().sites_php.get(&site.name).cloned() {
            versions.insert("php".into(), f);
        }
    }
    let mut first = stack_path_dirs(&root, &versions, &|p| p.is_dir());
    if let Some(n) = node_dir(&root) {
        first.push(n);
    }
    let base = std::env::var("PATH").unwrap_or_default();
    let php_root = win_path(&php::discover::php_root(&root));
    let base = match first.first().filter(|d| d.starts_with(php::discover::php_root(&root))) {
        Some(php_dir) => crate::env::path_edit::set_php_entry(&base, &php_root, &win_path(php_dir)).value,
        None => base,
    };
    let path = first.iter().map(|d| win_path(d)).chain(std::iter::once(base)).collect::<Vec<_>>().join(";");
    let label = versions.get("php").map(|v| php::discover::parse_version(v)).unwrap_or_else(|| "none".into());
    (path, label)
}

/// The terminal programs Kiln can open.
pub const TERMINALS: &[&str] = &["powershell", "pwsh", "cmd"];

fn find_on_path(exe: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe)).find(|p| p.is_file())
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
        None => Some(sites_dir(state)).filter(|d| d.is_dir()).unwrap_or_else(|| root.clone()),
    };
    let cfg = state.cfg();
    let (path, php_label) = stack_path(state, &cwd);
    let title = format!("Kiln: PHP {php_label}");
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
                sys.join("WindowsPowerShell").join("v1.0").join("powershell.exe")
            };
            let mut c = std::process::Command::new(exe);
            c.args(["-NoLogo", "-NoExit", "-Command", &format!("$Host.UI.RawUI.WindowTitle = '{title}'")]);
            c
        }
    };
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;
    cmd.current_dir(&cwd).env("PATH", path).creation_flags(CREATE_NEW_CONSOLE);
    cmd.spawn().map_err(|e| CmdError::win32(format!("cannot open a terminal: {e}")))?;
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
        assert!(all.contains(&root.join("bin/mysql/mysql-8.3.0/bin")) && all.contains(&root.join("bin/composer")));
        let none = stack_path_dirs(root, &v, &|p| p.ends_with("composer"));
        assert_eq!(none, [root.join("bin/composer")]);
    }
}
