//! Probing the database servers, and the Databases page state built from the probe.

use std::path::Path;
use std::time::Duration;

use crate::error::{CmdError, CmdResult};
use crate::ops::new_site::capture_split;
use crate::ops::postgres::{self, PgConn};
use crate::ops::{mysql, sites as site_ops, win_path};
use crate::state::AppState;
use crate::types::{
    DatabasesState, DbEngine, DbInfo, DbServer, DbServerState, ServiceState, SiteDb,
};

use super::*;

/// Asks the MySQL server who it is with the Settings login. Returns the wire status and, when
/// it answered, a connection to use.
pub fn probe(state: &AppState) -> (DbServer, Option<Conn>) {
    let login = mysql::login(state);
    let heidisql = heidisql_exe(state).is_some();
    let mut server = DbServer {
        state: DbServerState::NoServer,
        detail: String::new(),
        port: 3306,
        user: login.0.clone(),
        version: None,
        external: false,
        heidisql,
        can_dump: false,
    };
    let Some((client, port)) = mysql::client(state) else {
        server.detail = "No MySQL or MariaDB is configured. Install one on the Setup page.".into();
        return (server, None);
    };
    server.port = port;
    server.can_dump = dump_exe(&client).is_some();
    let svc_state = state.supervisor.status(mysql::SERVICE).state;
    let ours = matches!(svc_state, ServiceState::Running | ServiceState::Starting);
    let mut cmd = mysql::cmd(&client, port, &login, "SELECT VERSION()");
    cmd.args(["-N", "-B"]);
    match capture_split(&mut cmd, Duration::from_secs(8)) {
        Some((true, out, _)) => {
            let (label, mariadb) = product(&out);
            server.state = DbServerState::Ok;
            server.external = !ours;
            server.detail = if ours {
                format!("Port {port}, logged in as {}", login.0)
            } else {
                format!("{label} answers on port {port}, but Pilotlight did not start it (another server owns the port)")
            };
            server.version = Some(label);
            (
                server,
                Some(Conn {
                    client,
                    port,
                    login,
                    mariadb,
                }),
            )
        }
        Some((false, _, err)) if err.contains("Access denied") => {
            server.state = DbServerState::Login;
            server.detail = if login.1.is_empty() {
                format!("{} needs a password; enter the MySQL login", login.0)
            } else {
                format!(
                    "the password for {} was refused; check the MySQL login",
                    login.0
                )
            };
            (server, None)
        }
        _ if !ours => {
            server.state = DbServerState::Stopped;
            server.detail = format!("MySQL is stopped (port {port})");
            (server, None)
        }
        _ => {
            server.state = DbServerState::Unreachable;
            server.detail = format!("MySQL is {} but not answering on port {port}; the MySQL error log (Logs page) says why", if svc_state == ServiceState::Starting { "starting" } else { "running" });
            (server, None)
        }
    }
}

/// Asks Pilotlight's PostgreSQL who it is, as `postgres`.
pub fn probe_pg(state: &AppState) -> (DbServer, Option<PgConn>) {
    let mut server = DbServer {
        state: DbServerState::NoServer,
        detail: String::new(),
        port: postgres::DEFAULT_PORT,
        user: postgres::USER.into(),
        version: None,
        external: false,
        heidisql: false,
        can_dump: false,
    };
    let Some((client, port)) = postgres::client(state) else {
        server.detail = "No PostgreSQL is installed. Install one on the Setup page.".into();
        return (server, None);
    };
    server.port = port;
    let conn = PgConn {
        client,
        port,
        user: postgres::USER.into(),
    };
    server.can_dump = conn.dump_exe().is_some();
    let svc_state = state.supervisor.status(postgres::SERVICE).state;
    let ours = matches!(svc_state, ServiceState::Running | ServiceState::Starting);
    let mut cmd = conn.psql("postgres");
    cmd.args(["-c", "SELECT version()"]);
    match capture_split(&mut cmd, Duration::from_secs(8)) {
        Some((true, out, _)) => {
            let label = postgres::product(&out);
            server.state = DbServerState::Ok;
            server.external = !ours;
            server.detail = if ours {
                format!("Port {port}, logged in as {}", postgres::USER)
            } else {
                format!("{label} answers on port {port}, but Pilotlight did not start it (another server owns the port)")
            };
            server.version = Some(label);
            (server, Some(conn))
        }
        Some((false, _, err)) if postgres::starting_up(&err) => {
            server.state = DbServerState::Unreachable;
            server.detail = format!("PostgreSQL is still starting on port {port} (it recovers first after an unclean stop); refresh in a moment");
            (server, None)
        }
        Some((false, _, err)) if postgres::login_refused(&err) => {
            server.state = DbServerState::Login;
            server.detail = format!(
                "the server on port {port} refused {} without a password ({}). Pilotlight's own PostgreSQL trusts that login from this PC; this one is set up differently.",
                postgres::USER,
                postgres::client_error(&err)
            );
            (server, None)
        }
        _ if !ours => {
            server.state = DbServerState::Stopped;
            server.detail = format!("PostgreSQL is stopped (port {port})");
            (server, None)
        }
        _ => {
            server.state = DbServerState::Unreachable;
            server.detail = format!(
                "PostgreSQL is {} but not answering on port {port}; its console log (Logs page) says why",
                if svc_state == ServiceState::Starting { "starting" } else { "running" }
            );
            (server, None)
        }
    }
}

/// [`probe`] or [`probe_pg`], as a [`Server`].
pub fn probe_engine(state: &AppState, engine: DbEngine) -> (DbServer, Option<Server>) {
    match engine {
        DbEngine::Mysql => {
            let (s, c) = probe(state);
            (s, c.map(Server::My))
        }
        DbEngine::Postgresql => {
            let (s, c) = probe_pg(state);
            (s, c.map(Server::Pg))
        }
    }
}

/// The servers the stack has: a configured service with its client. MySQL is listed even
/// when missing, unless PostgreSQL is there, so the page can say how to get one.
pub fn engines(state: &AppState) -> Vec<DbEngine> {
    let mut out = Vec::new();
    if mysql::client(state).is_some() {
        out.push(DbEngine::Mysql);
    }
    if postgres::client(state).is_some() {
        out.push(DbEngine::Postgresql);
    }
    if out.is_empty() {
        out.push(DbEngine::Mysql);
    }
    out
}

/// Which server a Laravel `DB_CONNECTION` uses, if one of Pilotlight's (pure).
pub fn engine_of_connection(connection: &str) -> Option<DbEngine> {
    match connection.trim().to_ascii_lowercase().as_str() {
        "mysql" | "mariadb" => Some(DbEngine::Mysql),
        "pgsql" => Some(DbEngine::Postgresql),
        _ => None,
    }
}

/// A site's database settings from its .env, when it uses MySQL/MariaDB or PostgreSQL:
/// (server, database, host, port).
pub(super) fn site_db_env(site: &Path) -> Option<(DbEngine, String, String, Option<u16>)> {
    let text = crate::ops::artisan::read_env(site)?;
    let v = |k| crate::ops::artisan::env_value(&text, k).unwrap_or_default();
    let engine = engine_of_connection(&v("DB_CONNECTION"))?;
    let db = v("DB_DATABASE");
    (!db.is_empty()).then(|| (engine, db, v("DB_HOST"), v("DB_PORT").trim().parse().ok()))
}

/// Why a site's DB settings don't point at Pilotlight's server, if they don't. Pure.
pub fn site_db_problem(
    engine: DbEngine,
    host: &str,
    port: Option<u16>,
    ours: u16,
) -> Option<String> {
    let h = host.trim().to_ascii_lowercase();
    if !(h.is_empty() || h == "127.0.0.1" || h == "localhost" || h == "::1") {
        return Some(format!("DB_HOST is {host}, not this PC"));
    }
    match port {
        Some(p) if p != ours => Some(format!(
            "DB_PORT is {p}; Pilotlight's {} is on {ours}",
            engine_label(engine)
        )),
        _ => None,
    }
}

/// Everything the Databases page shows for one server.
pub fn status(state: &AppState, engine: DbEngine) -> DatabasesState {
    let (server, conn) = probe_engine(state, engine);
    let backups_dir = win_path(&backups_dir(state));
    let mut databases = Vec::new();
    let mut listing_error = None;
    let row = |name: String, tables: u32, bytes: u64| DbInfo {
        system: is_system(engine, &name),
        name,
        tables,
        bytes,
        sites: Vec::new(),
    };
    match &conn {
        Some(Server::My(conn)) => {
            // MySQL 8 caches table statistics for a day; ask for fresh sizes (MariaDB has no such variable)
            let sql = if conn.mariadb {
                LISTING.to_string()
            } else {
                format!("SET SESSION information_schema_stats_expiry = 0; {LISTING}")
            };
            match conn.query(&sql) {
                Ok(out) => {
                    databases = parse_listing(&out)
                        .into_iter()
                        .map(|(n, t, b)| row(n, t, b))
                        .collect()
                }
                Err(e) => listing_error = Some(e.to_string()),
            }
        }
        Some(Server::Pg(conn)) => match conn.query(postgres::LISTING) {
            Ok(out) => {
                // tables live per database in PostgreSQL: one short query each
                databases = postgres::parse_listing(&out)
                    .into_iter()
                    .map(|(name, bytes)| {
                        let tables = conn
                            .query_on(&name, postgres::TABLE_COUNT)
                            .ok()
                            .and_then(|t| t.trim().parse().ok())
                            .unwrap_or(0);
                        row(name, tables, bytes)
                    })
                    .collect()
            }
            Err(e) => listing_error = Some(e.to_string()),
        },
        None => {}
    }
    let mut sites = Vec::new();
    for f in site_ops::found(state) {
        let Some((site_engine, database, host, port)) = site_db_env(&f.path) else {
            continue;
        };
        if site_engine != engine {
            continue;
        }
        let problem = site_db_problem(engine, &host, port, server.port);
        let exists = problem.is_none()
            && databases
                .iter()
                .any(|d| d.name.eq_ignore_ascii_case(&database));
        if problem.is_none() {
            if let Some(d) = databases
                .iter_mut()
                .find(|d| d.name.eq_ignore_ascii_case(&database))
            {
                d.sites.push(f.domain.clone());
            }
        }
        sites.push(SiteDb {
            site: f.name,
            domain: f.domain,
            database,
            exists,
            problem,
        });
    }
    let mut server = server;
    if let Some(e) = listing_error {
        server.detail = format!("{}. Listing the databases failed: {e}", server.detail);
    }
    let backups = list_backups(state)
        .into_iter()
        .filter(|b| b.engine == engine)
        .collect();
    DatabasesState {
        engine,
        engines: engines(state),
        server,
        databases,
        sites,
        backups_dir,
        backups,
        backup_keep: state.cfg().prefs.db_backup_keep.max(1),
        tools: tools(state),
    }
}

pub(super) fn connect(state: &AppState, engine: DbEngine) -> CmdResult<Server> {
    let (server, conn) = probe_engine(state, engine);
    conn.ok_or(CmdError::Io(server.detail))
}
