//! Adminer, DBeaver and HeidiSQL: finding them and opening them on a database.

use std::path::PathBuf;
use std::process::Command;

use crate::error::{CmdError, CmdResult};
use crate::ops::postgres::{self};
use crate::ops::{mysql, sites as site_ops};
use crate::state::AppState;
use crate::types::{DbEngine, DbTools, ServiceState};

/// The database tools Pilotlight can open, and what stops Adminer from opening yet.
pub fn tools(state: &AppState) -> DbTools {
    let mut t = DbTools {
        dbeaver: crate::install::detect::dbeaver_exe().is_some(),
        web_server: site_ops::web_server(state).into(),
        ..Default::default()
    };
    let Some(url) = site_ops::adminer_url(state) else {
        return t;
    };
    let web = site_ops::web_server(state);
    let label = site_ops::web_label(state);
    let domain = format!("adminer.{}", site_ops::tld(state));
    let hosts = std::fs::read(crate::sites::hosts::hosts_path())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if !state.resolved().iter().any(|s| s.name == web) {
        t.adminer_problem = Some(format!(
            "Adminer runs in {label}, which is not installed. Install it on the Setup page."
        ));
    } else if !crate::sites::hosts::mapped(&hosts).contains(&domain) {
        t.adminer_problem = Some(format!(
            "{domain} is not in the hosts file yet. Apply adds it (Windows asks first)."
        ));
        t.adminer_fix = Some("apply".into());
    } else if state.supervisor.status(web).state != ServiceState::Running {
        t.adminer_problem = Some(format!("{label} is stopped, and Adminer runs in it."));
        t.adminer_fix = Some("start".into());
    }
    t.adminer = Some(url);
    t
}

/// Percent-encodes everything but unreserved characters (pure).
pub(super) fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// The Adminer address that opens `engine`'s server (pure). With no password (Pilotlight's own
/// servers), Pilotlight's index.php logs in from the link; otherwise Adminer's login form opens
/// filled in except the password, which never goes in a link.
pub fn adminer_link(
    base: &str,
    engine: DbEngine,
    port: u16,
    user: &str,
    has_password: bool,
    database: Option<&str>,
) -> String {
    let driver = match engine {
        DbEngine::Mysql => "server",
        DbEngine::Postgresql => "pgsql",
    };
    let host = format!("127.0.0.1:{port}");
    let mut url = if has_password {
        format!("{base}?{driver}={}&username={}", enc(&host), enc(user))
    } else {
        format!(
            "{base}?pilotlight={driver}&host={}&user={}",
            enc(&host),
            enc(user)
        )
    };
    if let Some(db) = database {
        url += &format!("&db={}", enc(db));
    }
    url
}

/// Opens Adminer in the browser on `engine`'s server (and one database). Writes Adminer's
/// site file first if it is missing.
pub fn open_adminer(state: &AppState, engine: DbEngine, database: Option<&str>) -> CmdResult<()> {
    let t = tools(state);
    let base = t.adminer.ok_or_else(|| {
        CmdError::not_found("Adminer is not installed; install it on the Setup page")
    })?;
    if let Some(p) = t.adminer_problem {
        return Err(CmdError::invalid(p));
    }
    site_ops::sync_vhosts(state)?;
    let url = match engine {
        DbEngine::Mysql => {
            let (_, port) = mysql::client(state)
                .ok_or_else(|| CmdError::not_found("no MySQL service is configured"))?;
            let (user, password) = mysql::login(state);
            adminer_link(&base, engine, port, &user, !password.is_empty(), database)
        }
        DbEngine::Postgresql => {
            let (_, port) = postgres::client(state)
                .ok_or_else(|| CmdError::not_found("no PostgreSQL is installed"))?;
            adminer_link(&base, engine, port, postgres::USER, false, database)
        }
    };
    let explorer = std::env::var_os("SystemRoot")
        .map_or_else(|| PathBuf::from("C:\\Windows"), PathBuf::from)
        .join("explorer.exe");
    let mut c = Command::new(explorer);
    c.arg(&url);
    if crate::util::sandbox::intercept(&c) {
        return Ok(());
    }
    c.spawn()
        .map_err(|e| CmdError::win32(format!("cannot open {url}: {e}")))?;
    Ok(())
}

/// DBeaver's `-con` connection spec for a temporary connection (pure). DBeaver takes a driver
/// name or id; the password is on its command line like HeidiSQL's, and left off when empty.
pub fn dbeaver_args(
    driver: &str,
    port: u16,
    (user, password): (&str, &str),
    database: Option<&str>,
) -> Vec<String> {
    let mut spec = vec![
        format!("driver={driver}"),
        "host=127.0.0.1".into(),
        format!("port={port}"),
        format!("user={user}"),
    ];
    if !password.is_empty() {
        spec.push(format!("password={password}"));
    }
    if let Some(db) = database {
        spec.push(format!("database={db}"));
    }
    spec.push(format!("name=Pilotlight {driver}"));
    spec.push("connect=true".into());
    vec![
        "-nosplash".into(),
        "-bringToFront".into(),
        "-con".into(),
        spec.join("|"),
    ]
}

/// Opens DBeaver connected to `engine`'s server.
pub fn open_dbeaver(state: &AppState, engine: DbEngine, database: Option<&str>) -> CmdResult<()> {
    let exe = crate::install::detect::dbeaver_exe().ok_or_else(|| {
        CmdError::not_found("DBeaver is not installed; install it on the Setup page")
    })?;
    let args = match engine {
        DbEngine::Mysql => {
            let (client, port) = mysql::client(state)
                .ok_or_else(|| CmdError::not_found("no MySQL service is configured"))?;
            let mariadb = client
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("mariadb");
            let (user, password) = mysql::login(state);
            dbeaver_args(
                if mariadb { "MariaDB" } else { "MySQL" },
                port,
                (&user, &password),
                database,
            )
        }
        DbEngine::Postgresql => {
            let (_, port) = postgres::client(state)
                .ok_or_else(|| CmdError::not_found("no PostgreSQL is installed"))?;
            dbeaver_args("PostgreSQL", port, (postgres::USER, ""), database)
        }
    };
    let mut c = Command::new(&exe);
    c.args(args);
    if let Some(dir) = exe.parent() {
        c.current_dir(dir);
    }
    if crate::util::sandbox::intercept(&c) {
        return Ok(());
    }
    c.spawn()
        .map_err(|e| CmdError::win32(format!("cannot start DBeaver: {e}")))?;
    Ok(())
}

/// `{root}\bin\heidisql\heidisql.exe` (Laragon ships it there).
pub fn heidisql_exe(state: &AppState) -> Option<PathBuf> {
    let p = state
        .root()
        .join("bin")
        .join("heidisql")
        .join("heidisql.exe");
    p.is_file().then_some(p)
}

/// HeidiSQL's command line for a connection (optionally opening one database). Pure.
/// The password is on HeidiSQL's command line, which other local processes can read, like
/// Laragon does; with no password it is left off.
pub fn heidisql_args(
    port: u16,
    (user, password): &(String, String),
    database: Option<&str>,
) -> Vec<String> {
    let mut a = vec![
        "--nettype=0".to_string(),
        "--host=127.0.0.1".into(),
        format!("--port={port}"),
        format!("--user={user}"),
    ];
    if !password.is_empty() {
        a.push(format!("--password={password}"));
    }
    if let Some(db) = database {
        a.push(format!("--databases={db}"));
    }
    a
}

/// Opens HeidiSQL logged in to Pilotlight's MySQL server.
pub fn open_heidisql(state: &AppState, database: Option<&str>) -> CmdResult<()> {
    let exe = heidisql_exe(state).ok_or_else(|| {
        CmdError::not_found("HeidiSQL is not installed in the stack's bin\\heidisql folder")
    })?;
    let (_, port) = mysql::client(state)
        .ok_or_else(|| CmdError::not_found("no MySQL service is configured"))?;
    let mut c = Command::new(&exe);
    c.args(heidisql_args(port, &mysql::login(state), database));
    if let Some(dir) = exe.parent() {
        c.current_dir(dir);
    }
    if crate::util::sandbox::intercept(&c) {
        return Ok(());
    }
    c.spawn()
        .map_err(|e| CmdError::win32(format!("cannot start HeidiSQL: {e}")))?;
    Ok(())
}
