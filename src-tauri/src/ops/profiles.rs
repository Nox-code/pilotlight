//! Profiles: saved stack setups (PHP, Node and service versions, web server, what to start).
//! Switching checks every version is still installed, stops everything, applies the changes
//! through the existing switch code (PHP hooks, PATH, laragon.ini mirror, site files), then
//! starts what the profile lists.

use std::collections::BTreeMap;

use crate::config::{self, Profile};
use crate::error::{CmdError, CmdResult};
use crate::ops::{lifecycle, site_procs, switch_php, PathEditFn};
use crate::services::guard;
use crate::services::manifest::{NGINX_SIDE, WEB_SERVERS};
use crate::state::AppState;
use crate::types::{
    ProfileChange, ProfileInfo, ProfileReport, ProfileStartable, ProfilesState, ServiceState,
};

/// Longest profile name.
pub const MAX_NAME: usize = 60;
/// Key of the web server in changes.
pub const WEB_SERVER: &str = "webServer";

/// The stack as it is now, for planning (pure input).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Now {
    pub versions: BTreeMap<String, String>,
    pub web_server: String,
}

/// What switching to a profile would do (pure output).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub changes: Vec<ProfileChange>,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
}

/// Services that belong to the web server the profile does not use: a missing version of one
/// of them does not stop the switch.
fn other_side(web_server: &str, key: &str) -> bool {
    if web_server == "nginx" {
        key == "apache"
    } else {
        NGINX_SIDE.contains(&key)
    }
}

fn label_of(labels: &BTreeMap<String, String>, key: &str) -> String {
    labels.get(key).cloned().unwrap_or_else(|| key.to_string())
}

/// Order the changes are applied and shown in: web server, PHP, services, Node.
fn rank(key: &str) -> u8 {
    match key {
        WEB_SERVER => 0,
        "php" => 1,
        "node" => 3,
        _ => 2,
    }
}

/// Compares a profile with the stack (pure). `installed` maps every key Pilotlight knows (`php`,
/// `node`, each versioned service) to its installed version folders.
pub fn plan(
    p: &Profile,
    now: &Now,
    installed: &BTreeMap<String, Vec<String>>,
    labels: &BTreeMap<String, String>,
) -> Plan {
    let mut out = Plan::default();
    if p.web_server != now.web_server {
        out.changes.push(ProfileChange {
            key: WEB_SERVER.into(),
            label: "Web server".into(),
            from: Some(now.web_server.clone()),
            to: p.web_server.clone(),
        });
    }
    for (key, want) in &p.versions {
        let label = label_of(labels, key);
        let Some(have) = installed.get(key) else {
            out.notes.push(format!(
                "{label} is not part of this stack any more; left out"
            ));
            continue;
        };
        if now.versions.get(key) == Some(want) {
            continue;
        }
        if !have.iter().any(|v| v == want) {
            if key == "node" || other_side(&p.web_server, key) {
                out.notes
                    .push(format!("{label} {want} is not installed; left as it is"));
            } else {
                out.problems.push(format!("{label} {want} is not installed (install it on the Setup page, or save the profile again)"));
            }
            continue;
        }
        out.changes.push(ProfileChange {
            key: key.clone(),
            label,
            from: now.versions.get(key).cloned(),
            to: want.clone(),
        });
    }
    out.changes.sort_by_key(|c| rank(&c.key));
    out
}

/// A name for a profile: trimmed, 1..=MAX_NAME characters, unique ignoring case among the
/// other profiles (pure).
pub fn check_name(name: &str, others: &[Profile], own_id: Option<&str>) -> CmdResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(CmdError::invalid("give the profile a name"));
    }
    if name.chars().count() > MAX_NAME {
        return Err(CmdError::invalid(format!(
            "a profile name has at most {MAX_NAME} characters"
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(CmdError::invalid(
            "a profile name cannot have control characters",
        ));
    }
    if others
        .iter()
        .any(|o| Some(o.id.as_str()) != own_id && o.name.eq_ignore_ascii_case(name))
    {
        return Err(CmdError::invalid(format!(
            "there is already a profile named {name}"
        )));
    }
    Ok(name.to_string())
}

/// A new id from the name: lowercase letters, digits and dashes, unique (pure).
pub fn new_id(name: &str, taken: &[Profile]) -> String {
    let base: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let base = if base.is_empty() {
        "profile".to_string()
    } else {
        base.chars().take(32).collect()
    };
    let mut id = base.clone();
    let mut n = 2;
    while taken.iter().any(|p| p.id == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// Start order: services in manifest order, then site processes as listed (pure).
pub fn start_order(start: &[String], service_order: &[String]) -> Vec<String> {
    let mut v: Vec<String> = start.to_vec();
    v.dedup();
    v.sort_by_key(|k| {
        service_order
            .iter()
            .position(|s| s == k)
            .unwrap_or(usize::MAX)
    });
    v
}

// ---- reading the stack ----------------------------------------------------------------------

fn node_folders(state: &AppState) -> Vec<String> {
    crate::install::detect::version_folders(&state.root().join("bin").join("nodejs"), "node.exe")
}

/// Installed version folders per key, and display names.
fn installed(state: &AppState) -> (BTreeMap<String, Vec<String>>, BTreeMap<String, String>) {
    let mut have = BTreeMap::new();
    let mut labels = BTreeMap::new();
    have.insert(
        "php".to_string(),
        crate::php::discover::discover(&state.root())
            .into_iter()
            .filter(|v| v.has_cgi)
            .map(|v| v.folder)
            .collect(),
    );
    labels.insert("php".to_string(), "PHP".to_string());
    for e in state.entries() {
        // every service's name, also for start lists that name the other web server's side
        labels.insert(e.info.name.clone(), e.info.label.clone());
        if e.resolved.is_some() && !e.info.versions.is_empty() && e.info.name != "php-fcgi" {
            have.insert(e.info.name.clone(), e.info.versions.clone());
        }
    }
    let node = node_folders(state);
    if !node.is_empty() {
        have.insert("node".to_string(), node);
        labels.insert("node".to_string(), "Node".to_string());
    }
    labels.insert(WEB_SERVER.to_string(), "Web server".to_string());
    (have, labels)
}

fn now(state: &AppState) -> Now {
    let cfg = state.cfg();
    let mut versions = BTreeMap::new();
    if let Some(php) = cfg.versions.get("php") {
        versions.insert("php".to_string(), php.clone());
    }
    for e in state.entries() {
        if e.resolved.is_some() && !e.info.versions.is_empty() && e.info.name != "php-fcgi" {
            if let Some(v) = &e.info.version {
                versions.insert(e.info.name.clone(), v.clone());
            }
        }
    }
    if let Some(node) = cfg
        .versions
        .get("node")
        .filter(|n| node_folders(state).contains(n))
    {
        versions.insert("node".to_string(), node.clone());
    }
    Now {
        versions,
        web_server: crate::ops::sites::web_server(state).to_string(),
    }
}

fn is_active(state: &AppState, key: &str) -> bool {
    matches!(
        state.supervisor.status(key).state,
        ServiceState::Starting | ServiceState::Running
    )
}

/// Services (enabled ones) and every site process, with whether each runs now.
fn startable(state: &AppState) -> Vec<ProfileStartable> {
    let mut out: Vec<ProfileStartable> = state
        .entries()
        .into_iter()
        .filter(|e| e.info.enabled && e.resolved.is_some())
        .map(|e| ProfileStartable {
            running: is_active(state, &e.info.name),
            key: e.info.name,
            label: e.info.label,
        })
        .collect();
    for (site, defs) in state.cfg().site_procs {
        for d in defs {
            let key = site_procs::key(&site, &d.id);
            out.push(ProfileStartable {
                running: is_active(state, &key),
                label: format!("{site}: {}", d.label),
                key,
            });
        }
    }
    out
}

/// Keys in `start` that cannot be started now, each with why.
fn unstartable(state: &AppState, p: &Profile) -> Vec<(String, String)> {
    let entries = state.entries();
    p.start
        .iter()
        .filter_map(|k| {
            let why = if site_procs::parse_key(k).is_some() {
                site_procs::label_of(state, k)
                    .is_none()
                    .then(|| format!("site process {k} was removed; not started"))
            } else {
                match entries
                    .iter()
                    .find(|e| &e.info.name == k && e.resolved.is_some())
                {
                    None => Some(format!("service {k} is gone; not started")),
                    Some(e) if other_side(&p.web_server, k) => Some(format!(
                        "{} belongs to the other web server; not started",
                        e.info.label
                    )),
                    _ => None,
                }
            };
            why.map(|w| (k.clone(), w))
        })
        .collect()
}

fn info_of(
    state: &AppState,
    p: &Profile,
    now: &Now,
    have: &BTreeMap<String, Vec<String>>,
    labels: &BTreeMap<String, String>,
) -> ProfileInfo {
    let mut plan = plan(p, now, have, labels);
    plan.notes
        .extend(unstartable(state, p).into_iter().map(|(_, why)| why));
    ProfileInfo {
        active: plan.changes.is_empty() && plan.problems.is_empty(),
        profile: p.clone(),
        changes: plan.changes,
        problems: plan.problems,
        notes: plan.notes,
    }
}

/// The stack as a profile would save it, with these things to start.
fn capture(state: &AppState, start: Vec<String>) -> Profile {
    let n = now(state);
    Profile {
        id: String::new(),
        name: String::new(),
        versions: n.versions,
        web_server: n.web_server,
        start,
    }
}

pub fn list(state: &AppState) -> ProfilesState {
    let (have, labels) = installed(state);
    let n = now(state);
    let startable = startable(state);
    let running: Vec<String> = startable
        .iter()
        .filter(|s| s.running)
        .map(|s| s.key.clone())
        .collect();
    ProfilesState {
        profiles: state
            .cfg()
            .profiles
            .iter()
            .map(|p| info_of(state, p, &n, &have, &labels))
            .collect(),
        current: capture(state, running),
        labels,
        startable,
    }
}

/// The profile the stack matches now, if any (for the tray check mark).
pub fn active_id(state: &AppState) -> Option<String> {
    list(state)
        .profiles
        .into_iter()
        .find(|p| p.active)
        .map(|p| p.profile.id)
}

// ---- changing the list ----------------------------------------------------------------------

fn save_cfg(
    state: &AppState,
    edit: impl FnOnce(&mut Vec<Profile>) -> CmdResult<()>,
) -> CmdResult<()> {
    let mut cfg = state.cfg_mut();
    let before = cfg.profiles.clone();
    edit(&mut cfg.profiles)?;
    if let Err(e) = config::save(&state.paths, &cfg) {
        cfg.profiles = before;
        return Err(CmdError::Io(format!("cannot save pilotlight.json: {e}")));
    }
    Ok(())
}

/// Saves the stack as it is now under `name`: a new profile, or over `id` when given.
/// `start` keeps only things that can be started.
pub fn save(
    state: &AppState,
    id: Option<&str>,
    name: &str,
    start: &[String],
) -> CmdResult<ProfilesState> {
    let keys: Vec<String> = startable(state).into_iter().map(|s| s.key).collect();
    let start: Vec<String> = start.iter().filter(|k| keys.contains(k)).cloned().collect();
    let mut p = capture(state, start);
    save_cfg(state, |list| {
        p.name = check_name(name, list, id)?;
        match id {
            Some(id) => {
                let slot = list
                    .iter_mut()
                    .find(|x| x.id == id)
                    .ok_or_else(|| CmdError::not_found(format!("no profile {id}")))?;
                p.id = id.to_string();
                *slot = p;
            }
            None => {
                p.id = new_id(&p.name, list);
                list.push(p);
            }
        }
        Ok(())
    })?;
    Ok(list(state))
}

pub fn rename(state: &AppState, id: &str, name: &str) -> CmdResult<ProfilesState> {
    save_cfg(state, |list| {
        let name = check_name(name, list, Some(id))?;
        let p = list
            .iter_mut()
            .find(|x| x.id == id)
            .ok_or_else(|| CmdError::not_found(format!("no profile {id}")))?;
        p.name = name;
        Ok(())
    })?;
    Ok(list(state))
}

pub fn delete(state: &AppState, id: &str) -> CmdResult<ProfilesState> {
    save_cfg(state, |list| {
        let n = list.len();
        list.retain(|p| p.id != id);
        if list.len() == n {
            return Err(CmdError::not_found(format!("no profile {id}")));
        }
        Ok(())
    })?;
    Ok(list(state))
}

// ---- switching ------------------------------------------------------------------------------

fn start_key(state: &AppState, key: &str) -> CmdResult<crate::types::ServiceStatus> {
    if site_procs::parse_key(key).is_some() {
        site_procs::start(state, key)
    } else {
        lifecycle::start(state, key)
    }
}

/// Starts `keys` again after a failed switch (best effort; shares are not restarted), returning
/// what failed.
fn start_all_of(state: &AppState, keys: &[String]) -> Vec<String> {
    keys.iter()
        .filter(|k| !k.starts_with(crate::ops::share::PREFIX))
        .filter_map(|k| {
            start_key(state, k)
                .err()
                .map(|e| format!("{k} did not start: {e}"))
        })
        .collect()
}

fn apply_change(
    state: &AppState,
    c: &ProfileChange,
    report: &mut ProfileReport,
    edit_path: PathEditFn,
) -> CmdResult<()> {
    match c.key.as_str() {
        WEB_SERVER => {
            let (_, warnings) = crate::ops::sites::set_web_server(state, &c.to)?;
            report.warnings.extend(warnings);
        }
        "php" => {
            let r = switch_php::run_with(state, &c.to, &|_| {}, edit_path)?;
            report.path.push(format!("PATH now has {}", r.path_added));
            report.backups.extend(r.backups);
            report.warnings.extend(r.warnings);
        }
        "node" => report
            .path
            .extend(crate::install::set_node_version(state, &c.to, edit_path)?),
        name => report
            .path
            .extend(lifecycle::set_service_version(state, name, &c.to, edit_path)?.path),
    }
    Ok(())
}

/// Switches the stack to profile `id`. Refuses when a needed version is missing. On a failed
/// step, the steps already done stay done (each is a normal switch with its own backups) and
/// the report names them; what was running is started again.
pub fn apply(state: &AppState, id: &str) -> CmdResult<ProfileReport> {
    apply_with(state, id, &super::real_path_edit)
}

/// [`apply`] with the PATH editor given (tests use a fake one: PHP switches edit the user PATH).
pub fn apply_with(state: &AppState, id: &str, edit_path: PathEditFn) -> CmdResult<ProfileReport> {
    let p = state
        .cfg()
        .profiles
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| CmdError::not_found(format!("no profile {id}")))?;
    if !WEB_SERVERS.contains(&p.web_server.as_str()) {
        return Err(CmdError::invalid(format!(
            "profile {} names an unknown web server: {}",
            p.name, p.web_server
        )));
    }
    guard::check(state.mode())?;
    let (have, labels) = installed(state);
    let info = info_of(state, &p, &now(state), &have, &labels);
    if !info.problems.is_empty() {
        return Err(CmdError::invalid(format!(
            "cannot switch to {}: {}",
            p.name,
            info.problems.join("; ")
        )));
    }
    let mut report = ProfileReport {
        id: p.id.clone(),
        name: p.name.clone(),
        changes: Vec::new(),
        stopped: Vec::new(),
        started: Vec::new(),
        backups: Vec::new(),
        path: Vec::new(),
        warnings: info.notes,
    };

    let was_running = state.supervisor.running_names();
    if !info.changes.is_empty() {
        for r in lifecycle::stop_all(state).results {
            if !r.ok {
                let restart = start_all_of(state, &was_running);
                let e = r
                    .error
                    .map_or_else(|| "unknown error".to_string(), |e| e.to_string());
                let tail = if restart.is_empty() {
                    String::new()
                } else {
                    format!("; {}", restart.join("; "))
                };
                return Err(CmdError::Io(format!(
                    "{} did not stop: {e}. Nothing was changed{tail}",
                    r.name
                )));
            }
        }
        report.stopped = was_running
            .iter()
            .filter(|n| !is_active(state, n))
            .cloned()
            .collect();
    }

    for c in &info.changes {
        if let Err(e) = apply_change(state, c, &mut report, edit_path) {
            let done = if report.changes.is_empty() {
                "nothing".to_string()
            } else {
                report
                    .changes
                    .iter()
                    .map(|c| format!("{} {}", c.label, c.to))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let restart = start_all_of(state, &was_running);
            let tail = if restart.is_empty() {
                String::new()
            } else {
                format!("; {}", restart.join("; "))
            };
            return Err(e.with_suffix(&format!(
                " while switching {} to {} (already switched: {done}{tail})",
                c.label, c.to
            )));
        }
        report.changes.push(c.clone());
    }

    let order: Vec<String> = state.entries().into_iter().map(|e| e.info.name).collect();
    let skip: Vec<String> = unstartable(state, &p).into_iter().map(|(k, _)| k).collect();
    for k in start_order(&p.start, &order) {
        if skip.contains(&k) || is_active(state, &k) {
            continue;
        }
        match start_key(state, &k) {
            Ok(_) => report.started.push(k),
            Err(e) => report.warnings.push(format!("{k} did not start: {e}")),
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
    fn have(pairs: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.iter().map(|s| s.to_string()).collect()))
            .collect()
    }
    fn profile(versions: &[(&str, &str)], web: &str) -> Profile {
        Profile {
            id: "p".into(),
            name: "P".into(),
            versions: map(versions),
            web_server: web.into(),
            start: vec![],
        }
    }

    #[test]
    fn plans_only_what_differs_in_switch_order() {
        let installed = have(&[
            ("php", &["php-8.3", "php-8.4"]),
            ("mysql", &["mariadb-11", "mysql-8"]),
            ("apache", &["httpd-2.4"]),
            ("node", &["node-22", "node-20"]),
        ]);
        let labels = map(&[("php", "PHP"), ("mysql", "MySQL"), ("node", "Node")]);
        let now = Now {
            versions: map(&[
                ("php", "php-8.4"),
                ("mysql", "mariadb-11"),
                ("apache", "httpd-2.4"),
                ("node", "node-22"),
            ]),
            web_server: "apache".into(),
        };
        let p = profile(
            &[
                ("node", "node-20"),
                ("php", "php-8.3"),
                ("mysql", "mysql-8"),
                ("apache", "httpd-2.4"),
            ],
            "nginx",
        );
        let out = plan(&p, &now, &installed, &labels);
        let keys: Vec<&str> = out.changes.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, ["webServer", "php", "mysql", "node"]);
        assert_eq!(out.changes[1].from.as_deref(), Some("php-8.4"));
        assert_eq!(out.changes[1].label, "PHP");
        assert!(out.problems.is_empty() && out.notes.is_empty());

        let same = profile(&[("php", "php-8.4"), ("mysql", "mariadb-11")], "apache");
        assert_eq!(plan(&same, &now, &installed, &labels), Plan::default());
    }

    #[test]
    fn missing_versions_block_unless_they_do_not_matter() {
        let installed = have(&[
            ("php", &["php-8.4"]),
            ("mysql", &["mariadb-11"]),
            ("apache", &["httpd-2.4"]),
            ("nginx", &["nginx-1.27"]),
            ("node", &["node-22"]),
        ]);
        let now = Now {
            versions: map(&[
                ("php", "php-8.4"),
                ("mysql", "mariadb-11"),
                ("apache", "httpd-2.4"),
                ("nginx", "nginx-1.27"),
            ]),
            web_server: "nginx".into(),
        };
        // PHP gone: blocks; Apache gone while the profile uses Nginx: a note; Node gone: a note;
        // a service whose manifest went away: a note
        let p = profile(
            &[
                ("php", "php-7.4"),
                ("apache", "httpd-2.2"),
                ("node", "node-16"),
                ("redis", "redis-7"),
            ],
            "nginx",
        );
        let out = plan(&p, &now, &installed, &BTreeMap::new());
        assert_eq!(out.problems.len(), 1, "{out:?}");
        assert!(out.problems[0].starts_with("php php-7.4 is not installed"));
        assert_eq!(out.notes.len(), 3, "{out:?}");
        assert!(out.changes.is_empty());
        // the web server in use must be there
        let p = profile(&[("nginx", "nginx-1.25")], "nginx");
        assert_eq!(
            plan(&p, &now, &installed, &BTreeMap::new()).problems.len(),
            1
        );
        let p = profile(&[("nginx", "nginx-1.25")], "apache");
        let out = plan(&p, &now, &installed, &BTreeMap::new());
        assert!(out.problems.is_empty() && out.notes.len() == 1 && out.changes.len() == 1);
    }

    #[test]
    fn names_and_ids() {
        let taken = vec![profile(&[], "apache")];
        assert_eq!(
            check_name("  Laravel 11 ", &[], None).unwrap(),
            "Laravel 11"
        );
        assert!(check_name("   ", &[], None).is_err());
        assert!(check_name(&"x".repeat(61), &[], None).is_err());
        assert!(check_name("a\tb", &[], None).is_err());
        assert!(check_name("p", &taken, None).is_err());
        assert!(
            check_name("p", &taken, Some("p")).is_ok(),
            "renaming to its own name"
        );
        assert_eq!(new_id("Old PHP 7.4!", &[]), "old-php-7-4");
        assert_eq!(new_id("P", &taken), "p-2");
        assert_eq!(new_id("+++", &[]), "profile");
    }

    #[test]
    fn starts_services_in_manifest_order_then_site_processes() {
        let order: Vec<String> = ["mysql", "apache", "mailpit"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let start: Vec<String> = ["site:blog:vite", "mailpit", "mysql"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            start_order(&start, &order),
            ["mysql", "mailpit", "site:blog:vite"]
        );
    }

    fn get(port: u16) -> String {
        use std::io::{Read, Write};
        let Ok(mut c) = std::net::TcpStream::connect(("127.0.0.1", port)) else {
            return String::new();
        };
        let _ = c.set_read_timeout(Some(std::time::Duration::from_secs(10)));
        let _ =
            c.write_all(b"GET /index.php HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        let mut out = String::new();
        let _ = c.read_to_string(&mut out);
        out
    }

    /// `PILOTLIGHT_LIVE_SERVE=<a live_serve folder>`: installs Nginx into its stack if missing (port
    /// 8089), adds a second "PHP" (a junction to the same PHP), then switches between an
    /// Apache + MySQL profile and an Nginx + other-PHP profile, checking the web server answers
    /// each time. The PATH editor is a fake; the hosts file is never touched.
    #[test]
    #[ignore]
    fn live_profiles() {
        use crate::config::AppPaths;
        use crate::env::PathEditOutcome;
        use std::cell::RefCell;
        use std::path::{Path, PathBuf};
        let base = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
        let paths = AppPaths::from_home(base.join("home"), false);
        crate::seed::seed_defaults(&paths).unwrap();
        let ng = paths.services.join("nginx.toml");
        let t = std::fs::read_to_string(&ng).unwrap();
        let t: String = t
            .split_inclusive('\n')
            .map(|l| {
                if l.trim_end() == "port = 80" {
                    l.replacen("80", "8089", 1)
                } else {
                    l.to_string()
                }
            })
            .collect();
        std::fs::write(&ng, t).unwrap();
        let cfg = crate::config::load(&paths).unwrap();
        let state = AppState::new(paths, cfg);
        let root = state.root();
        if crate::install::detect::version_folders(&root.join("bin").join("nginx"), "nginx.exe")
            .is_empty()
        {
            crate::install::install(&state, crate::types::Tool::Nginx, None, &|_| {}).unwrap();
        }

        let path = RefCell::new(String::from(r"C:\Windows"));
        let edit = |_: &Path, f: &dyn Fn(&str) -> String| {
            let before = path.borrow().clone();
            let after = f(&before);
            *path.borrow_mut() = after.clone();
            Ok(PathEditOutcome {
                changed: before != after,
                before,
                after,
                backup: None,
            })
        };

        // a second PHP: a junction with another version in its name
        let php_root = root.join("bin").join("php");
        let real = crate::php::discover::discover(&root)
            .into_iter()
            .find(|v| !v.folder.contains("-pilotlightalt"))
            .expect("a PHP in the stack")
            .folder;
        let alt = format!(
            "{}-pilotlightalt",
            real.replacen("php-", "php-9.9.9-from-", 1)
        );
        let alt_dir = php_root.join(&alt);
        if !alt_dir.exists() {
            let ok = crate::util::cmd::background("cmd")
                .args(["/d", "/c", "mklink", "/J"])
                .arg(&alt_dir)
                .arg(php_root.join(&real))
                .status()
                .unwrap()
                .success();
            assert!(ok, "mklink /J");
        }
        // start from Apache on the real PHP
        crate::ops::sites::set_web_server(&state, "apache").unwrap();
        if state.cfg().versions.get("php") != Some(&real) {
            switch_php::run_with(&state, &real, &|_| {}, &edit).unwrap();
        }
        state.cfg_mut().profiles.clear();

        lifecycle::start(&state, "mysql").unwrap();
        lifecycle::start(&state, "apache").unwrap();
        let s = save(
            &state,
            None,
            "Apache stack",
            &["apache".into(), "mysql".into(), "no-such".into()],
        )
        .unwrap();
        let a = s.profiles[0].clone();
        println!("saved: {:?}", a.profile);
        assert!(a.active && a.profile.start == ["apache", "mysql"], "{a:?}");
        assert_eq!(a.profile.versions.get("php"), Some(&real));
        let body = get(8089);
        assert!(body.contains("200 OK"), "apache answers: {body}");

        let mut versions = a.profile.versions.clone();
        versions.insert("php".into(), alt.clone());
        let b = Profile {
            id: "nginx-alt".into(),
            name: "Nginx alt".into(),
            versions,
            web_server: "nginx".into(),
            start: vec!["php-fcgi".into(), "nginx".into(), "apache".into()],
        };
        state.cfg_mut().profiles.push(b);
        let s = list(&state);
        let b = s
            .profiles
            .iter()
            .find(|p| p.profile.id == "nginx-alt")
            .unwrap();
        println!("plan b: {:?} notes {:?}", b.changes, b.notes);
        assert!(
            !b.active
                && b.changes.iter().map(|c| c.key.as_str()).collect::<Vec<_>>()
                    == ["webServer", "php"]
        );
        assert_eq!(b.notes.len(), 1, "apache belongs to the other web server");

        let r = apply_with(&state, "nginx-alt", &edit).unwrap();
        println!("to b: {r:?}");
        assert_eq!(r.changes.len(), 2);
        assert!(
            r.stopped.contains(&"apache".to_string()) && r.stopped.contains(&"mysql".to_string())
        );
        assert_eq!(r.started, ["php-fcgi", "nginx"]);
        assert!(
            path.borrow().contains(&alt),
            "PATH names the other PHP: {}",
            path.borrow()
        );
        assert!(
            r.path.iter().any(|p| p.contains(&alt)),
            "the report says PATH changed: {:?}",
            r.path
        );
        assert_eq!(state.cfg().versions.get("php"), Some(&alt));
        assert_eq!(
            state.supervisor.status("mysql").state,
            ServiceState::Stopped
        );
        let body = get(8089);
        assert!(body.contains("200 OK"), "nginx answers: {body}");
        assert!(
            list(&state)
                .profiles
                .iter()
                .find(|p| p.profile.id == "nginx-alt")
                .unwrap()
                .active
        );

        // a profile naming a PHP that is gone: refused before anything stops
        let mut c = Profile {
            id: "gone".into(),
            name: "Gone".into(),
            ..a.profile.clone()
        };
        c.versions.insert("php".into(), "php-5.6.40-gone".into());
        state.cfg_mut().profiles.push(c);
        let e = apply_with(&state, "gone", &edit).unwrap_err().to_string();
        assert!(e.contains("not installed"), "{e}");
        assert_eq!(
            state.supervisor.status("nginx").state,
            ServiceState::Running,
            "nothing stopped"
        );

        let r = apply_with(&state, &a.profile.id, &edit).unwrap();
        println!("back to a: {r:?}");
        assert_eq!(r.started, ["mysql", "apache"]);
        assert_eq!(crate::ops::sites::web_server(&state), "apache");
        assert_eq!(state.cfg().versions.get("php"), Some(&real));
        let body = get(8089);
        assert!(body.contains("200 OK"), "apache answers again: {body}");

        // cleanup
        lifecycle::stop_all(&state);
        state.cfg_mut().profiles.clear();
        crate::config::save(&state.paths, &state.cfg()).unwrap();
        std::fs::remove_dir(&alt_dir).unwrap();
    }
}
