//! The Doctor page: one read-only pass over the stack, PHP, the network and every site, with a fix
//! offered for each finding that has one. Nothing here changes anything; a fix is an ordinary
//! command the page runs when it is clicked.

use std::collections::BTreeSet;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

use crate::ops::artisan::{env_value, read_env};
use crate::ops::{databases, mail, monitor_loop, sites, win_path};
use crate::php::{discover, ini};
use crate::services::guard;
use crate::state::AppState;
use crate::types::*;
use crate::util::paths::same_path;
use crate::{config, env, install, ports, winsvc};

/// Extensions Laravel can't run without.
const REQUIRED_EXT: &[&str] = &["curl", "fileinfo", "mbstring", "openssl"];
/// Extensions most projects end up needing.
const USUAL_EXT: &[&str] = &["intl", "pdo_mysql", "pdo_sqlite", "zip"];
/// Folders Laravel writes to.
const LARAVEL_DIRS: &[&str] = &[
    "storage/logs",
    "storage/framework/cache",
    "storage/framework/sessions",
    "storage/framework/views",
    "bootstrap/cache",
];

fn check(
    group: DoctorGroup,
    id: impl Into<String>,
    level: DoctorLevel,
    title: impl Into<String>,
    detail: impl Into<String>,
    fix: Option<DoctorFix>,
) -> DoctorCheck {
    DoctorCheck {
        id: id.into(),
        group,
        level,
        title: title.into(),
        detail: detail.into(),
        fix,
    }
}

fn open(view: &str) -> Option<DoctorFix> {
    Some(DoctorFix::Open { view: view.into() })
}

/// Runs every check.
pub fn run(state: &AppState) -> DoctorReport {
    use DoctorGroup::Stack;
    let root = state.root();
    if !config::validate_root(&root) {
        return DoctorReport {
            checks: vec![check(
                Stack,
                "root",
                DoctorLevel::Problem,
                "No stack folder",
                "Choose or create the folder that holds PHP, the servers and your sites.",
                open("setup"),
            )],
        };
    }
    // the slow parts (running tools for their versions, asking the databases) don't wait for each other
    let (tools, dbs, rest) = std::thread::scope(|s| {
        let tools = s.spawn(|| tool_checks(state));
        let dbs = s.spawn(|| database_checks(state));
        let mut rest = service_checks(state);
        rest.extend(php_checks(state));
        rest.extend(network_checks(state));
        rest.extend(site_checks(state));
        let failed = |what: &str| {
            vec![check(
                Stack,
                format!("failed:{what}"),
                DoctorLevel::Warning,
                format!("The {what} check didn't finish"),
                "Pilotlight's own log has the details.",
                Some(DoctorFix::Logs {
                    group: "pilotlight".into(),
                }),
            )]
        };
        (
            tools.join().unwrap_or_else(|_| failed("tools")),
            dbs.join().unwrap_or_else(|_| failed("databases")),
            rest,
        )
    });
    let mut checks: Vec<DoctorCheck> = tools.into_iter().chain(rest).chain(dbs).collect();
    // groups in order, worst first within each; a stable sort keeps related checks together
    checks.sort_by_key(|c| (c.group, std::cmp::Reverse(c.level)));
    DoctorReport { checks }
}

// ---- stack ------------------------------------------------------------------------------------

fn tool_checks(state: &AppState) -> Vec<DoctorCheck> {
    let mut out = Vec::new();
    let mut fine = Vec::new();
    for t in install::setup_state(state).tools {
        let id = format!("tool:{}", t.label);
        match t.health {
            ToolHealth::Ok => fine.push(t.label),
            ToolHealth::Optional => {}
            ToolHealth::Missing => out.push(check(
                DoctorGroup::Stack,
                id,
                // no site runs without these; the rest is only missed by projects that use it
                match t.tool {
                    Tool::Php | Tool::Apache | Tool::Nginx | Tool::Vcredist => DoctorLevel::Problem,
                    _ => DoctorLevel::Warning,
                },
                format!("{} is missing", t.label),
                t.note.unwrap_or(format!("{}.", t.purpose)),
                open("setup"),
            )),
            // PHP's own checks say this in more detail
            ToolHealth::Warn if t.tool == Tool::Php => {}
            ToolHealth::Warn => out.push(check(
                DoctorGroup::Stack,
                id,
                DoctorLevel::Warning,
                format!("{} needs attention", t.label),
                t.note.unwrap_or_default(),
                open("setup"),
            )),
        }
    }
    if !fine.is_empty() {
        out.push(check(
            DoctorGroup::Stack,
            "tools",
            DoctorLevel::Ok,
            "Tools are installed",
            format!("{}.", fine.join(", ")),
            None,
        ));
    }
    out
}

fn service_checks(state: &AppState) -> Vec<DoctorCheck> {
    let mut out = Vec::new();
    for e in state.entries().iter().filter(|e| e.info.enabled) {
        let status = state.supervisor.status(&e.info.name);
        if status.state == ServiceState::Crashed {
            out.push(check(
                DoctorGroup::Stack,
                format!("crashed:{}", e.info.name),
                DoctorLevel::Problem,
                format!("{} stopped unexpectedly", e.info.label),
                status
                    .last_error
                    .unwrap_or_else(|| "Its log usually says why.".into()),
                Some(DoctorFix::Logs {
                    group: e.info.name.clone(),
                }),
            ));
        }
    }
    if guard::guard_applies(state.mode()) && guard::laragon_running() {
        out.push(check(
            DoctorGroup::Stack,
            "laragon",
            DoctorLevel::Problem,
            "Laragon is running",
            "Pilotlight doesn't start services while Laragon runs on the same folder. Close Laragon first.",
            None,
        ));
    }
    out
}

// ---- PHP --------------------------------------------------------------------------------------

/// The value of a php.ini setting, unquoted (`None` when unset, empty or commented out). Pure.
fn ini_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.trim().split_once('='))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().trim_matches('"').to_string())
        .next_back()
        .filter(|v| !v.is_empty())
}

/// The extensions of `wanted` whose DLL is there but switched off. One with no DLL is built in, or
/// not part of that PHP, so nothing is said about it. Pure.
fn switched_off(info: &PhpIniInfo, wanted: &[&str]) -> Vec<String> {
    info.extensions
        .iter()
        .filter(|e| e.available && !e.enabled && wanted.contains(&e.name.as_str()))
        .map(|e| e.name.clone())
        .collect()
}

/// What one PHP folder's php.ini gets wrong.
fn ini_checks(dir: &Path, folder: &str, usual: &[&str]) -> Vec<DoctorCheck> {
    use DoctorGroup::Php;
    let version = discover::parse_version(folder);
    let info = ini::info(dir, folder);
    let mut out = Vec::new();
    if !info.exists {
        let template = info.templates.first().cloned();
        out.push(check(
            Php,
            format!("ini:{folder}"),
            DoctorLevel::Problem,
            format!("PHP {version} has no php.ini"),
            "Without one it runs with no extensions, so Laravel and most projects won't start.",
            match template {
                Some(template) => Some(DoctorFix::CreatePhpIni {
                    folder: folder.into(),
                    template,
                }),
                None => open("php"),
            },
        ));
        return out;
    }
    for (kind, wanted, level, why) in [
        (
            "required",
            REQUIRED_EXT,
            DoctorLevel::Problem,
            "Laravel and Composer need them.",
        ),
        (
            "usual",
            usual,
            DoctorLevel::Warning,
            "Projects often need them, for databases, Composer packages and formatting.",
        ),
    ] {
        let off = switched_off(&info, wanted);
        if !off.is_empty() {
            out.push(check(
                Php,
                format!("ext:{kind}:{folder}"),
                level,
                format!("PHP {version} has extensions switched off"),
                format!("{}. {why}", off.join(", ")),
                Some(DoctorFix::PhpExtensions {
                    folder: folder.into(),
                    names: off,
                }),
            ));
        }
    }
    let gone: Vec<&str> = info
        .extensions
        .iter()
        .filter(|e| e.enabled && !e.available)
        .map(|e| e.name.as_str())
        .collect();
    if !gone.is_empty() {
        out.push(check(
            Php,
            format!("ext:gone:{folder}"),
            DoctorLevel::Warning,
            format!("PHP {version} loads extensions it doesn't have"),
            format!(
                "php.ini switches on {}, but the DLL isn't in the ext folder, so PHP prints a warning every time it starts.",
                gone.join(", ")
            ),
            open("php"),
        ));
    }
    let text = std::fs::read(&info.path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let bundle = ini_value(&text, "curl.cainfo").or_else(|| ini_value(&text, "openssl.cafile"));
    let missing = match &bundle {
        None => Some("php.ini names no CA bundle".to_string()),
        Some(p) if !Path::new(p).is_file() => {
            Some(format!("The CA bundle in php.ini, {p}, doesn't exist"))
        }
        Some(_) => None,
    };
    if let Some(what) = missing {
        out.push(check(
            Php,
            format!("ca:{folder}"),
            DoctorLevel::Warning,
            format!("PHP {version} can't check HTTPS certificates"),
            format!("{what}, so HTTPS calls from PHP can fail. Set curl.cainfo and openssl.cafile in php.ini to the bundle shown on the Certificates page."),
            open("config"),
        ));
    }
    if out.is_empty() {
        out.push(check(
            Php,
            format!("ini:{folder}"),
            DoctorLevel::Ok,
            format!("PHP {version} is set up"),
            "php.ini, the extensions Laravel needs and the CA bundle.",
            None,
        ));
    }
    out
}

/// Which `php` a new terminal runs, against the one Pilotlight has selected. Pure.
fn path_check(found: Option<&Path>, want: &Path, system_path: &str) -> DoctorCheck {
    use DoctorGroup::Php;
    let folder = want
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let version = discover::parse_version(&folder);
    let switch = Some(DoctorFix::SwitchPhp { folder });
    let Some(exe) = found else {
        return check(
            Php,
            "path",
            DoctorLevel::Warning,
            "php isn't on PATH",
            format!("A new terminal can't run php or composer. Switching to PHP {version} again adds it."),
            switch,
        );
    };
    let dir = exe.parent().unwrap_or(exe).to_string_lossy().into_owned();
    if same_path(&dir, &want.to_string_lossy()) {
        return check(
            Php,
            "path",
            DoctorLevel::Ok,
            "Terminals use the right PHP",
            format!("php in a new terminal is PHP {version}."),
            None,
        );
    }
    // Windows searches the system PATH before the user's, which is the one a switch edits
    let in_system = system_path
        .split(';')
        .any(|p| same_path(p.trim().trim_matches('"'), &dir));
    let detail = if in_system {
        format!("A new terminal runs the one in {dir}. That folder is in the system PATH, which Windows searches before yours. Take it out under Environment Variables in Windows' settings.")
    } else {
        format!("A new terminal runs the one in {dir}. Switching to PHP {version} again puts Pilotlight's first.")
    };
    check(
        Php,
        "path",
        DoctorLevel::Warning,
        "Another PHP comes first on PATH",
        detail,
        if in_system { None } else { switch },
    )
}

fn php_checks(state: &AppState) -> Vec<DoctorCheck> {
    let root = state.root();
    let php_root = discover::php_root(&root);
    let installed = discover::discover(&root);
    if installed.is_empty() {
        return Vec::new(); // the tools check says PHP is missing
    }
    let cfg = state.cfg();
    let selected = cfg
        .versions
        .get("php")
        .filter(|f| installed.iter().any(|v| &&v.folder == f));
    let mut out = Vec::new();
    match selected {
        Some(f) => out.push(path_check(
            env::fresh::which("php.exe").as_deref(),
            &php_root.join(f),
            &env::fresh::machine_path(),
        )),
        None => out.push(check(
            DoctorGroup::Php,
            "selected",
            DoctorLevel::Problem,
            "No PHP version is selected",
            "Switch to one of the installed versions.",
            open("php"),
        )),
    }

    let list = sites::found(state);
    let mut usual = USUAL_EXT.to_vec();
    if list.iter().any(|f| {
        read_env(&f.path)
            .and_then(|t| env_value(&t, "DB_CONNECTION"))
            .is_some_and(|c| c == "pgsql")
    }) {
        usual.push("pdo_pgsql");
    }
    // the versions something runs on: the stack's, and those sites are pinned to
    let mut used: BTreeSet<&String> = selected.into_iter().collect();
    for f in &list {
        let Some(folder) = cfg.sites_php.get(&f.name) else {
            continue;
        };
        if installed.iter().any(|v| &v.folder == folder) {
            used.insert(folder);
        } else {
            out.push(check(
                DoctorGroup::Sites,
                format!("site:{}:php", f.name),
                DoctorLevel::Problem,
                format!("{} is pinned to a PHP that isn't installed", f.domain),
                format!("{folder} is gone. Pick another version on the site's row, or install it again."),
                open("sites"),
            ));
        }
    }
    for f in used {
        out.extend(ini_checks(&php_root.join(f), f, &usual));
    }
    out
}

// ---- network ----------------------------------------------------------------------------------

/// A port of an enabled service that another program holds. Pure.
fn port_check(label: &str, status: &PortStatus) -> Option<DoctorCheck> {
    let PortStatus::Conflict { port, owner } = status else {
        return None;
    };
    let who = if owner.name.is_empty() {
        format!("process {}", owner.pid)
    } else {
        format!("{} (PID {})", owner.name, owner.pid)
    };
    Some(check(
        DoctorGroup::Network,
        format!("port:{port}:{label}"),
        DoctorLevel::Problem,
        format!("{label} can't use port {port}"),
        match &owner.service {
            Some(s) => format!("{who}, the Windows service {s}, has it."),
            None => format!("{who} has it. Close that program, or give one of them another port."),
        },
        match &owner.service {
            Some(name) => Some(DoctorFix::StopOsService {
                name: name.clone(),
                label: label.into(),
            }),
            None => open("monitor"),
        },
    ))
}

fn network_checks(state: &AppState) -> Vec<DoctorCheck> {
    use DoctorGroup::Network;
    let mut out = Vec::new();

    let entries = state.entries();
    let enabled: Vec<_> = entries.iter().filter(|e| e.info.enabled).collect();
    let before = out.len();
    match crate::monitor::sampler::Sampler::new() {
        Ok(mut sampler) => {
            let tick = sampler.sample(
                &monitor_loop::build_inputs(&entries, &state.supervisor.managed()),
                &ports::listeners(),
                &winsvc::service_pids(),
                false,
            );
            for e in &enabled {
                if let Some(s) = tick.services.iter().find(|s| s.name == e.info.name) {
                    out.extend(s.ports.iter().filter_map(|p| port_check(&e.info.label, p)));
                }
            }
            if out.len() == before && !enabled.is_empty() {
                out.push(check(
                    Network,
                    "ports",
                    DoctorLevel::Ok,
                    "Ports are clear",
                    "No other program holds a port your services use.",
                    None,
                ));
            }
        }
        Err(e) => out.push(check(
            Network,
            "ports",
            DoctorLevel::Warning,
            "The ports couldn't be checked",
            e.to_string(),
            open("monitor"),
        )),
    }

    let st = sites::status(state);
    if !st.sites.is_empty() {
        let mut waiting = Vec::new();
        if st.pending > 0 {
            waiting.push(format!(
                "{} web server file{} to update",
                st.pending,
                if st.pending == 1 { "" } else { "s" }
            ));
        }
        if !st.hosts_missing.is_empty() {
            waiting.push(format!(
                "not in the hosts file: {}",
                st.hosts_missing.join(", ")
            ));
        }
        if st.include.as_ref().is_some_and(|i| !i.included) {
            waiting.push("Apache's config doesn't include the site files yet".into());
        }
        out.push(if waiting.is_empty() {
            check(
                Network,
                "apply",
                DoctorLevel::Ok,
                "Site names and web server files are up to date",
                format!("{} answer on this PC.", plural(st.sites.len(), "site")),
                None,
            )
        } else {
            check(
                Network,
                "apply",
                DoctorLevel::Problem,
                "Site changes are waiting to be applied",
                format!(
                    "{}. Windows asks for permission if the hosts file has to change.",
                    capitalise(&waiting.join("; "))
                ),
                Some(DoctorFix::ApplySites),
            )
        });
    }
    match (st.https, st.ca_trusted) {
        (true, Some(true)) => out.push(check(
            Network,
            "https",
            DoctorLevel::Ok,
            "HTTPS is trusted",
            "Windows trusts the certificates of your sites.",
            None,
        )),
        (true, _) => out.push(check(
            Network,
            "https",
            DoctorLevel::Problem,
            "Windows doesn't trust your sites' certificates",
            "Browsers warn about every https:// site until it does. Windows asks you to confirm.",
            Some(DoctorFix::TrustCa),
        )),
        (false, _) => {}
    }
    for b in &st.broken {
        out.push(check(
            DoctorGroup::Sites,
            format!("broken:{}", b.folder),
            DoctorLevel::Warning,
            format!("{} is a link that leads nowhere", b.folder),
            b.reason.clone(),
            open("sites"),
        ));
    }
    out
}

fn plural(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

// ---- sites ------------------------------------------------------------------------------------

/// Whether files can be made in `dir`, asked of Windows without making one: opening the folder
/// for FILE_ADD_FILE does the same permission check.
fn can_write(dir: &Path) -> bool {
    const FILE_ADD_FILE: u32 = 0x2;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000; // needed to open a folder at all
    std::fs::OpenOptions::new()
        .access_mode(FILE_ADD_FILE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)
        .is_ok()
}

/// What a Laravel project folder is missing. `url` is the address Pilotlight serves it at.
fn laravel_checks(name: &str, domain: &str, dir: &Path, url: &str) -> Vec<DoctorCheck> {
    let mut out = Vec::new();
    let mut add = |id: &str, level, title: String, detail: String, fix| {
        out.push(check(
            DoctorGroup::Sites,
            format!("site:{name}:{id}"),
            level,
            title,
            detail,
            fix,
        ))
    };
    let action = |id: &str| {
        Some(DoctorFix::RunAction {
            id: id.into(),
            site: name.into(),
        })
    };
    let has_vendor = dir.join("vendor").join("autoload.php").is_file();
    let env = read_env(dir);
    if env.is_none() {
        add(
            "env",
            DoctorLevel::Problem,
            format!("{domain} has no .env"),
            "Set up after cloning makes one, with an app key, and installs the packages.".into(),
            action("laravel-setup"),
        );
    } else if !has_vendor {
        add(
            "vendor",
            DoctorLevel::Problem,
            format!("{domain} is missing its Composer packages"),
            "There's no vendor folder, so no page loads.".into(),
            action("composer-install"),
        );
    }
    if let Some(env) = &env {
        if env_value(env, "APP_KEY").is_none_or(|k| k.trim().is_empty()) {
            add(
                "key",
                DoctorLevel::Problem,
                format!("{domain} has no app key"),
                if has_vendor {
                    "APP_KEY is empty in .env, so pages that use sessions or cookies fail.".into()
                } else {
                    "APP_KEY is empty in .env. Install the Composer packages first, then check again.".into()
                },
                // key:generate needs the packages
                has_vendor.then(|| DoctorFix::GenerateAppKey { site: name.into() }),
            );
        }
        let app_url = env_value(env, "APP_URL").unwrap_or_default();
        if !crate::ops::artisan::app_url_matches(&app_url, domain) {
            add(
                "url",
                DoctorLevel::Warning,
                format!("{domain} has a different APP_URL"),
                format!(
                    "It's {}, so links in mail and from the queue point there instead of {url}.",
                    if app_url.is_empty() {
                        "empty"
                    } else {
                        &app_url
                    }
                ),
                Some(DoctorFix::AppUrl { site: name.into() }),
            );
        }
    }
    let gone: Vec<&str> = LARAVEL_DIRS
        .iter()
        .filter(|d| !dir.join(d).is_dir())
        .copied()
        .collect();
    let locked: Vec<&str> = LARAVEL_DIRS
        .iter()
        .filter(|d| dir.join(d).is_dir() && !can_write(&dir.join(d)))
        .copied()
        .collect();
    if !gone.is_empty() {
        add(
            "dirs",
            DoctorLevel::Problem,
            format!("{domain} is missing folders Laravel writes to"),
            format!("Create {}.", gone.join(", ")),
            Some(DoctorFix::OpenFolder {
                path: win_path(dir),
            }),
        );
    }
    if !locked.is_empty() {
        add(
            "locked",
            DoctorLevel::Problem,
            format!("{domain} can't write to its own folders"),
            format!(
                "Windows doesn't let you write to {}. Check the folder's permissions.",
                locked.join(", ")
            ),
            Some(DoctorFix::OpenFolder {
                path: win_path(dir),
            }),
        );
    }
    out
}

fn site_checks(state: &AppState) -> Vec<DoctorCheck> {
    let mut out = Vec::new();
    let scheme = sites::scheme(state);
    let mail = mail::status(state);
    let mut fine = Vec::new();
    for f in sites::found(state).iter().filter(|f| f.laravel) {
        let found = laravel_checks(
            &f.name,
            &f.domain,
            &f.path,
            &format!("{scheme}://{}", f.domain),
        );
        if found.is_empty() {
            fine.push(f.domain.clone());
        }
        out.extend(found);
    }
    if !fine.is_empty() {
        out.push(check(
            DoctorGroup::Sites,
            "laravel",
            DoctorLevel::Ok,
            format!("{} set up", plural(fine.len(), "Laravel site")),
            format!(
                "{}: .env, app key, packages and writable folders.",
                fine.join(", ")
            ),
            None,
        ));
    }
    if mail.mailpit.installed {
        // only mail that leaves the PC: a site that logs its mail, or keeps it in memory, does no harm
        for s in mail.sites.iter().filter(|s| {
            !s.ok && !matches!(s.mailer.to_ascii_lowercase().as_str(), "" | "log" | "array")
        }) {
            out.push(check(
                DoctorGroup::Sites,
                format!("site:{}:mail", s.site),
                DoctorLevel::Warning,
                format!("{} sends real mail", s.domain),
                format!(
                    "It {}, not to Mailpit, so test mail can reach real people.",
                    s.detail
                ),
                Some(DoctorFix::SiteMail {
                    site: s.site.clone(),
                }),
            ));
        }
    }
    out
}

fn database_checks(state: &AppState) -> Vec<DoctorCheck> {
    let mut out = Vec::new();
    // a stopped server takes two seconds to not answer: ask only the ones a site uses, at once
    let used: Vec<DbEngine> = sites::found(state)
        .iter()
        .filter_map(|f| databases::site_db_env(&f.path).map(|(engine, ..)| engine))
        .collect();
    let states: Vec<(DbEngine, DatabasesState)> = std::thread::scope(|s| {
        let asked: Vec<_> = databases::engines(state)
            .into_iter()
            .filter(|e| used.contains(e))
            .map(|e| (e, s.spawn(move || databases::status(state, e))))
            .collect();
        asked
            .into_iter()
            .filter_map(|(e, t)| t.join().ok().map(|st| (e, st)))
            .collect()
    });
    for (engine, st) in states {
        let label = databases::engine_label(engine);
        for s in &st.sites {
            if let Some(p) = &s.problem {
                out.push(check(
                    DoctorGroup::Sites,
                    format!("site:{}:db", s.site),
                    DoctorLevel::Warning,
                    format!("{} uses another database server", s.domain),
                    format!("{p}. Ignore this if you meant it to."),
                    Some(DoctorFix::OpenFolder {
                        path: win_path(&sites::sites_dir(state).join(&s.site)),
                    }),
                ));
            }
        }
        let ours: Vec<_> = st.sites.iter().filter(|s| s.problem.is_none()).collect();
        if ours.is_empty() {
            continue;
        }
        let users = ours
            .iter()
            .map(|s| s.domain.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let unchecked = match st.server.state {
            DbServerState::Ok => None,
            DbServerState::Login => Some((
                format!("{label} refuses the login from Settings"),
                format!(
                    "{}. Used by {users}.",
                    st.server.detail.trim_end_matches('.')
                ),
                open("settings"),
            )),
            DbServerState::Stopped => Some((
                format!("{label} is stopped"),
                format!("Start it to check the databases of {users}."),
                Some(DoctorFix::StartDatabase { engine }),
            )),
            DbServerState::NoServer | DbServerState::Unreachable => Some((
                format!("{label} isn't answering"),
                format!(
                    "{}. Used by {users}.",
                    st.server.detail.trim_end_matches('.')
                ),
                open("databases"),
            )),
        };
        if let Some((title, detail, fix)) = unchecked {
            out.push(check(
                DoctorGroup::Sites,
                format!("db:{label}"),
                DoctorLevel::Warning,
                title,
                detail,
                fix,
            ));
            continue;
        }
        let missing: Vec<_> = ours.iter().filter(|s| !s.exists).collect();
        for s in &missing {
            out.push(check(
                DoctorGroup::Sites,
                format!("site:{}:db", s.site),
                DoctorLevel::Problem,
                format!("{} has no database", s.domain),
                format!("Its .env names {}, which {label} doesn't have.", s.database),
                Some(DoctorFix::SiteDatabase {
                    site: s.site.clone(),
                }),
            ));
        }
        if missing.is_empty() {
            out.push(check(
                DoctorGroup::Sites,
                format!("db:{label}"),
                DoctorLevel::Ok,
                format!("{label} has the databases your sites use"),
                ours.iter()
                    .map(|s| s.database.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
                    + ".",
                None,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn ids(checks: &[DoctorCheck]) -> Vec<&str> {
        checks.iter().map(|c| c.id.as_str()).collect()
    }

    #[test]
    fn ini_values_ignore_comments_and_quotes() {
        let t =
            "[curl]\r\n;curl.cainfo = x\r\ncurl.cainfo = \"C:/a b/c.pem\"\r\nopenssl.cafile=\r\n";
        assert_eq!(ini_value(t, "curl.cainfo").as_deref(), Some("C:/a b/c.pem"));
        assert_eq!(ini_value(t, "openssl.cafile"), None);
        assert_eq!(ini_value(";curl.cainfo = x", "curl.cainfo"), None);
    }

    fn php(ini: Option<&str>) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir(d.path().join("ext")).unwrap();
        for e in ["curl", "mbstring", "zip"] {
            fs::write(d.path().join("ext").join(format!("php_{e}.dll")), "").unwrap();
        }
        fs::write(d.path().join("php.ini-development"), "").unwrap();
        if let Some(t) = ini {
            fs::write(d.path().join("php.ini"), t).unwrap();
        }
        d
    }

    #[test]
    fn a_missing_php_ini_is_the_only_finding() {
        let d = php(None);
        let c = ini_checks(d.path(), "php-8.4.1", USUAL_EXT);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].level, DoctorLevel::Problem);
        assert_eq!(
            c[0].fix,
            Some(DoctorFix::CreatePhpIni {
                folder: "php-8.4.1".into(),
                template: "development".into()
            })
        );
    }

    #[test]
    fn extensions_that_are_off_gone_or_built_in() {
        // openssl and fileinfo have no DLL here (built in): not mentioned
        let d = php(Some("extension=curl\nextension=redis\n"));
        let c = ini_checks(d.path(), "php-8.4.1", USUAL_EXT);
        assert_eq!(
            ids(&c),
            [
                "ext:required:php-8.4.1",
                "ext:usual:php-8.4.1",
                "ext:gone:php-8.4.1",
                "ca:php-8.4.1"
            ]
        );
        assert_eq!(
            c[0].fix,
            Some(DoctorFix::PhpExtensions {
                folder: "php-8.4.1".into(),
                names: vec!["mbstring".into()]
            })
        );
        assert!(c[2].detail.contains("redis"));
    }

    #[test]
    fn a_good_php_ini_is_one_ok() {
        let d = php(None);
        let pem = d.path().join("cacert.pem");
        fs::write(&pem, "").unwrap();
        fs::write(
            d.path().join("php.ini"),
            format!(
                "extension=curl\nextension=mbstring\nextension=zip\ncurl.cainfo=\"{}\"\n",
                pem.display()
            ),
        )
        .unwrap();
        let c = ini_checks(d.path(), "php-8.4.1", USUAL_EXT);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].level, DoctorLevel::Ok);
    }

    #[test]
    fn path_says_whether_a_switch_can_help() {
        let want = Path::new("C:\\s\\bin\\php\\php-8.4.1");
        let at = |exe: Option<&str>, system: &str| path_check(exe.map(Path::new), want, system);

        let ok = at(Some("C:\\s\\bin\\php\\php-8.4.1\\php.exe"), "");
        assert_eq!(ok.level, DoctorLevel::Ok);

        let none = at(None, "");
        assert!(matches!(none.fix, Some(DoctorFix::SwitchPhp { .. })));

        let user = at(Some("C:\\xampp\\php\\php.exe"), "C:\\a");
        assert!(matches!(user.fix, Some(DoctorFix::SwitchPhp { .. })));

        // the system PATH comes first, so switching would change nothing
        let system = at(Some("C:\\xampp\\php\\php.exe"), "C:\\a;C:\\xampp\\php\\");
        assert_eq!(system.level, DoctorLevel::Warning);
        assert_eq!(system.fix, None);
        assert!(system.detail.contains("system PATH"));
    }

    #[test]
    fn only_a_conflict_is_a_port_finding() {
        assert!(port_check("Apache", &PortStatus::Free { port: 80 }).is_none());
        let owner = |service: Option<&str>| PortStatus::Conflict {
            port: 80,
            owner: ProcessRef {
                pid: 4,
                name: "w3wp.exe".into(),
                exe: None,
                service: service.map(String::from),
            },
        };
        let c = port_check("Apache", &owner(Some("W3SVC"))).unwrap();
        assert_eq!(
            c.fix,
            Some(DoctorFix::StopOsService {
                name: "W3SVC".into(),
                label: "Apache".into()
            })
        );
        assert_eq!(
            port_check("Apache", &owner(None)).unwrap().fix,
            open("monitor")
        );
    }

    #[test]
    fn a_fresh_clone_and_a_finished_laravel_site() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        let run = || laravel_checks("blog", "blog.test", p, "http://blog.test");
        assert_eq!(ids(&run()), ["site:blog:env", "site:blog:dirs"]);

        fs::write(p.join(".env"), "APP_KEY=\nAPP_URL=http://localhost\n").unwrap();
        for f in LARAVEL_DIRS {
            fs::create_dir_all(p.join(f)).unwrap();
        }
        let c = run();
        assert_eq!(
            ids(&c),
            ["site:blog:vendor", "site:blog:key", "site:blog:url"]
        );
        assert_eq!(c[1].fix, None, "key:generate needs the packages");

        fs::create_dir(p.join("vendor")).unwrap();
        fs::write(p.join("vendor").join("autoload.php"), "").unwrap();
        assert!(matches!(
            run()[0].fix,
            Some(DoctorFix::GenerateAppKey { .. })
        ));

        fs::write(
            p.join(".env"),
            "APP_KEY=base64:x\nAPP_URL=http://blog.test\n",
        )
        .unwrap();
        assert!(run().is_empty());
        assert_eq!(
            fs::read_dir(p.join("storage/logs")).unwrap().count(),
            0,
            "checking leaves nothing behind"
        );
    }

    #[test]
    fn levels_and_groups_sort_the_way_the_page_shows_them() {
        assert!(
            DoctorLevel::Problem > DoctorLevel::Warning && DoctorLevel::Warning > DoctorLevel::Ok
        );
        assert!(DoctorGroup::Stack < DoctorGroup::Php && DoctorGroup::Network < DoctorGroup::Sites);
    }
}
