//! The Databases page: what Pilotlight's database servers hold (MySQL/MariaDB and PostgreSQL), and
//! creating, dropping, backing up and restoring databases through the stack's own clients
//! (`mysql.exe` / `mysqldump.exe` with the login from Settings; `psql.exe` / `pg_dump.exe` as
//! `postgres`). Also the server probe the new-site wizard uses.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::error::{CmdError, CmdResult};
use crate::ops::new_site::{capture_split, capture_split_input};
use crate::ops::postgres::{self, PgConn};
use crate::ops::{lifecycle, mysql, sites as site_ops, win_path};
use crate::state::AppState;
use crate::types::{
    DatabasesState, DbBackup, DbBackupFile, DbEngine, DbInfo, DbServer, DbServerState, DbTools,
    RestoreResult, ServiceState, SiteDb,
};

/// Shown, never dropped.
pub const SYSTEM_DBS: &[&str] = &["information_schema", "mysql", "performance_schema", "sys"];
const QUERY_TIMEOUT: Duration = Duration::from_secs(15);
const DUMP_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// "MySQL" / "PostgreSQL" in messages.
pub fn engine_label(engine: DbEngine) -> &'static str {
    match engine {
        DbEngine::Mysql => "MySQL",
        DbEngine::Postgresql => "PostgreSQL",
    }
}

/// The databases Pilotlight shows but never drops or restores (pure).
pub fn is_system(engine: DbEngine, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    match engine {
        DbEngine::Mysql => SYSTEM_DBS.contains(&lower.as_str()),
        DbEngine::Postgresql => postgres::SYSTEM_DBS.contains(&lower.as_str()),
    }
}

/// How to reach the MySQL server once it answered.
pub struct Conn {
    pub client: PathBuf,
    pub port: u16,
    pub login: (String, String),
    pub mariadb: bool,
}

impl Conn {
    /// `mysql.exe` in batch mode (tab-separated, no headers, escaped values) running `sql`.
    fn batch(&self, sql: &str) -> Command {
        let mut c = mysql::cmd(&self.client, self.port, &self.login, sql);
        c.args(["-N", "-B"]);
        c
    }

    /// Runs `sql`; Ok(stdout) or the client's error message.
    pub fn query(&self, sql: &str) -> CmdResult<String> {
        match capture_split(&mut self.batch(sql), QUERY_TIMEOUT) {
            Some((true, out, _)) => Ok(out),
            Some((false, _, err)) => Err(CmdError::Io(client_error(&err))),
            None => Err(CmdError::Io(format!(
                "MySQL did not answer within {} s",
                QUERY_TIMEOUT.as_secs()
            ))),
        }
    }

    fn dump_exe(&self) -> Option<PathBuf> {
        dump_exe(&self.client)
    }

    fn set_password(&self, c: &mut Command) {
        if self.login.1.is_empty() {
            c.env_remove("MYSQL_PWD");
        } else {
            c.env("MYSQL_PWD", &self.login.1);
        }
    }
}

/// A server that answered: MySQL/MariaDB or PostgreSQL.
pub enum Server {
    My(Conn),
    Pg(PgConn),
}

impl Server {
    pub fn engine(&self) -> DbEngine {
        match self {
            Server::My(_) => DbEngine::Mysql,
            Server::Pg(_) => DbEngine::Postgresql,
        }
    }

    pub fn port(&self) -> u16 {
        match self {
            Server::My(c) => c.port,
            Server::Pg(c) => c.port,
        }
    }

    /// Every database's name.
    fn existing(&self) -> CmdResult<Vec<String>> {
        Ok(match self {
            Server::My(c) => c
                .query("SELECT SCHEMA_NAME FROM information_schema.SCHEMATA")?
                .lines()
                .map(unescape_batch)
                .collect(),
            Server::Pg(c) => c
                .query(postgres::EXISTING)?
                .lines()
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect(),
        })
    }

    /// An empty database: utf8mb4 (Laravel's default collation) or UTF-8.
    fn create(&self, name: &str) -> CmdResult<()> {
        match self {
            Server::My(c) => c.query(&format!(
                "CREATE DATABASE {} CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci",
                quote_ident(name)
            )),
            Server::Pg(c) => c.query(&format!(
                "CREATE DATABASE {} ENCODING 'UTF8'",
                postgres::quote_ident(name)
            )),
        }
        .map(|_| ())
    }

    /// Drops a database; PostgreSQL's open connections (a queue worker, say) are closed first.
    fn drop(&self, name: &str) -> CmdResult<()> {
        match self {
            Server::My(c) => c.query(&format!("DROP DATABASE {}", quote_ident(name))),
            Server::Pg(c) => c.query(&format!(
                "DROP DATABASE {} WITH (FORCE)",
                postgres::quote_ident(name)
            )),
        }
        .map(|_| ())
    }

    /// The dump command writing one database to `file`; the dump recreates the database itself.
    fn dump_cmd(&self, name: &str, file: &Path) -> CmdResult<Command> {
        match self {
            Server::My(conn) => {
                let exe = conn.dump_exe().ok_or_else(|| {
                    CmdError::not_found(format!(
                        "no mysqldump.exe next to {}",
                        win_path(&conn.client)
                    ))
                })?;
                let mut c = Command::new(&exe);
                c.args([
                    "-h",
                    "127.0.0.1",
                    "-P",
                    &conn.port.to_string(),
                    "-u",
                    &conn.login.0,
                ]);
                // no date in the file, so an unchanged database dumps to the same bytes
                c.args([
                    "--single-transaction",
                    "--routines",
                    "--events",
                    "--triggers",
                    "--skip-dump-date",
                    "--default-character-set=utf8mb4",
                ]);
                c.arg(format!("--result-file={}", file.to_string_lossy()));
                c.args(["--databases", name]);
                conn.set_password(&mut c);
                Ok(c)
            }
            Server::Pg(conn) => conn.dump_cmd(name, file).ok_or_else(|| {
                CmdError::not_found(format!("no pg_dump.exe next to {}", win_path(&conn.client)))
            }),
        }
    }

    fn dump_tool(&self) -> &'static str {
        match self {
            Server::My(_) => "mysqldump",
            Server::Pg(_) => "pg_dump",
        }
    }

    /// Feeds a dump to the client. Err(the client's message) when it stopped part way.
    fn load(&self, file: &Path) -> Result<(), String> {
        let out = match self {
            Server::My(conn) => {
                let input = std::fs::File::open(file).map_err(|e| e.to_string())?;
                let mut c = Command::new(&conn.client);
                c.args([
                    "-h",
                    "127.0.0.1",
                    "-P",
                    &conn.port.to_string(),
                    "-u",
                    &conn.login.0,
                    "--default-character-set=utf8mb4",
                ]);
                conn.set_password(&mut c);
                capture_split_input(&mut c, Stdio::from(input), DUMP_TIMEOUT)
            }
            Server::Pg(conn) => capture_split(&mut conn.load_cmd(file), DUMP_TIMEOUT),
        };
        match out {
            Some((true, _, _)) => Ok(()),
            Some((false, _, err)) => Err(self.client_error(&err)),
            None => Err(format!(
                "it did not finish within {} min",
                DUMP_TIMEOUT.as_secs() / 60
            )),
        }
    }

    fn client_error(&self, err: &str) -> String {
        match self {
            Server::My(_) => client_error(err),
            Server::Pg(_) => postgres::client_error(err),
        }
    }
}

fn dump_exe(client: &Path) -> Option<PathBuf> {
    let dir = client.parent()?;
    ["mysqldump.exe", "mariadb-dump.exe"]
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
}

/// The useful line of a mysql.exe failure: the `ERROR ...` line, without the client's
/// warnings (MariaDB's client warns about SSL on every passwordless login). Pure.
pub fn client_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    lines
        .iter()
        .find(|l| l.starts_with("ERROR"))
        .or_else(|| {
            lines
                .iter()
                .find(|l| !l.starts_with("WARNING") && !l.contains("[Warning]"))
        })
        .map_or_else(
            || "mysql.exe failed without a message".to_string(),
            |l| l.to_string(),
        )
}

/// "MariaDB 12.3.3" / "MySQL 8.3.0" from `SELECT VERSION()`, and whether it is MariaDB. Pure.
pub fn product(version: &str) -> (String, bool) {
    let v = version.trim();
    let num = v.split('-').next().unwrap_or(v);
    if v.to_ascii_lowercase().contains("mariadb") {
        (format!("MariaDB {num}"), true)
    } else {
        (format!("MySQL {num}"), false)
    }
}

/// One value of mysql.exe's batch output, unescaped (`\t`, `\n`, `\0`, `\\`). Pure.
pub fn unescape_batch(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('0') => out.push('\0'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

/// A backtick-quoted identifier. Pure.
pub fn quote_ident(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// A name Pilotlight will create: letters, digits, `_`, `-` and `$`, at most 64 characters (63 for
/// PostgreSQL), not a system database. Pure.
pub fn validate_new_name(engine: DbEngine, name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("enter a name".into());
    }
    let max = if engine == DbEngine::Postgresql {
        63
    } else {
        64
    };
    if name.chars().count() > max {
        return Err(format!("at most {max} characters"));
    }
    if let Some(c) = name
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '$')))
    {
        return Err(format!(
            "{c:?} is not allowed; use letters, digits, _ and -"
        ));
    }
    if is_system(engine, name) {
        return Err(format!("{name} is a system database"));
    }
    Ok(())
}

/// Parses the listing query's rows: name, table count, bytes. Pure.
pub fn parse_listing(out: &str) -> Vec<(String, u32, u64)> {
    out.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let name = unescape_batch(f.next()?);
            let tables = f.next()?.trim().parse().ok()?;
            let bytes = f.next()?.trim().parse::<f64>().ok()? as u64;
            Some((name, tables, bytes))
        })
        .collect()
}

const LISTING: &str = "SELECT s.SCHEMA_NAME, COUNT(t.TABLE_NAME), COALESCE(SUM(t.DATA_LENGTH + t.INDEX_LENGTH), 0) \
     FROM information_schema.SCHEMATA s LEFT JOIN information_schema.TABLES t ON t.TABLE_SCHEMA = s.SCHEMA_NAME \
     GROUP BY s.SCHEMA_NAME ORDER BY s.SCHEMA_NAME";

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
fn site_db_env(site: &Path) -> Option<(DbEngine, String, String, Option<u16>)> {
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

fn connect(state: &AppState, engine: DbEngine) -> CmdResult<Server> {
    let (server, conn) = probe_engine(state, engine);
    conn.ok_or(CmdError::Io(server.detail))
}

/// Creates an empty database (utf8mb4 on MySQL, UTF-8 on PostgreSQL).
pub fn create(state: &AppState, engine: DbEngine, name: &str) -> CmdResult<()> {
    let name = name.trim();
    validate_new_name(engine, name).map_err(CmdError::invalid)?;
    let conn = connect(state, engine)?;
    if conn
        .existing()?
        .iter()
        .any(|d| d.eq_ignore_ascii_case(name))
    {
        return Err(CmdError::invalid(format!(
            "a database named {name} already exists"
        )));
    }
    conn.create(name)
}

/// Creates the database a site's .env names (DB_DATABASE) on the server its DB_CONNECTION
/// says, if it is missing.
pub fn create_for_site(state: &AppState, site: &str) -> CmdResult<String> {
    let f = site_ops::found(state)
        .into_iter()
        .find(|f| f.name == site)
        .ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
    let (engine, db, host, port) = site_db_env(&f.path).ok_or_else(|| {
        CmdError::invalid(format!(
            "{}'s .env does not use a MySQL or PostgreSQL database with a DB_DATABASE",
            f.domain
        ))
    })?;
    let conn = connect(state, engine)?;
    if let Some(p) = site_db_problem(engine, &host, port, conn.port()) {
        return Err(CmdError::invalid(format!("{}: {p}", f.domain)));
    }
    if conn.existing()?.iter().any(|d| d.eq_ignore_ascii_case(&db)) {
        return Ok(db);
    }
    if db.contains(['`', '"']) || db.chars().any(char::is_control) || db.chars().count() > 63 {
        return Err(CmdError::invalid(format!(
            "DB_DATABASE {db:?} is not a name Pilotlight will create"
        )));
    }
    conn.create(&db)?;
    Ok(db)
}

pub fn backups_dir(state: &AppState) -> PathBuf {
    state.paths.backups.join("db")
}

/// Why a backup was made; it is part of the file name, so the list and the automatic clean-up
/// can tell them apart. Only automatic ones are ever deleted by Pilotlight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupKind {
    Manual,
    Auto,
    BeforeRestore,
    BeforeDrop,
}

impl BackupKind {
    const ALL: [BackupKind; 4] = [
        BackupKind::Manual,
        BackupKind::Auto,
        BackupKind::BeforeRestore,
        BackupKind::BeforeDrop,
    ];

    fn suffix(self) -> &'static str {
        match self {
            BackupKind::Manual => "",
            BackupKind::Auto => "-auto",
            BackupKind::BeforeRestore => "-before-restore",
            BackupKind::BeforeDrop => "-before-drop",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            BackupKind::Manual => "manual",
            BackupKind::Auto => "auto",
            BackupKind::BeforeRestore => "beforeRestore",
            BackupKind::BeforeDrop => "beforeDrop",
        }
    }
}

/// The file extension per server: PostgreSQL's dumps are `.pg.sql`, so a restore knows which
/// server to feed without opening the file.
fn backup_ext(engine: DbEngine) -> &'static str {
    match engine {
        DbEngine::Mysql => ".sql",
        DbEngine::Postgresql => ".pg.sql",
    }
}

/// A backup file name: `<db>-<date>-<time>[-<n>]<kind>.sql` (`.pg.sql` for PostgreSQL), with
/// characters Windows refuses replaced. Pure.
pub fn backup_name(engine: DbEngine, db: &str, date: &str, time: &str, kind: BackupKind) -> String {
    let safe: String = db
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '$') {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!(
        "{safe}-{date}-{time}{}{}",
        kind.suffix(),
        backup_ext(engine)
    )
}

/// The parts of a [`backup_name`]: (server, database as written in the name, `YYYY-MM-DD`,
/// `HHMMSS`, kind). None for files Pilotlight did not name. Pure.
pub fn parse_backup_name(file: &str) -> Option<(DbEngine, String, String, String, BackupKind)> {
    let (engine, stem) = match file.strip_suffix(".pg.sql") {
        Some(s) => (DbEngine::Postgresql, s),
        None => (DbEngine::Mysql, file.strip_suffix(".sql")?),
    };
    let (stem, kind) = BackupKind::ALL[1..]
        .iter()
        .find_map(|k| stem.strip_suffix(k.suffix()).map(|s| (s, *k)))
        .unwrap_or((stem, BackupKind::Manual));
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    // a `-<n>` added when two backups landed in the same second
    let stem = match stem.rsplit_once('-') {
        Some((head, n))
            if (1..=3).contains(&n.len())
                && n.bytes().all(|b| b.is_ascii_digit())
                && head.rsplit_once('-').is_some_and(|(_, t)| digits(t, 6)) =>
        {
            head
        }
        _ => stem,
    };
    let mut parts = stem.rsplitn(5, '-');
    let (time, day, month, year, db) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    if !(digits(time, 6) && digits(day, 2) && digits(month, 2) && digits(year, 4)) || db.is_empty()
    {
        return None;
    }
    Some((
        engine,
        db.to_string(),
        format!("{year}-{month}-{day}"),
        time.to_string(),
        kind,
    ))
}

/// The database a `mysqldump --databases` file creates, from its first lines. Pure.
pub fn dump_database(head: &str) -> Option<String> {
    let line = head.lines().find(|l| l.starts_with("CREATE DATABASE "))?;
    let rest = &line[line.find('`')? + 1..];
    let mut name = String::new();
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '`' {
            if chars.peek() == Some(&'`') {
                chars.next();
                name.push('`');
                continue;
            }
            return (!name.is_empty()).then_some(name);
        }
        name.push(c);
    }
    None
}

fn dump_database_of(engine: DbEngine, head: &str) -> Option<String> {
    match engine {
        DbEngine::Mysql => dump_database(head),
        DbEngine::Postgresql => postgres::dump_database(head),
    }
}

fn read_head(path: &Path) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; 16 * 1024];
    let n = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut buf))
        .unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// Every backup in `backups\db` (both servers), newest first.
pub fn list_backups(state: &AppState) -> Vec<DbBackupFile> {
    let dir = backups_dir(state);
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<DbBackupFile> = rd
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let (engine, name_db, date, time, kind) = parse_backup_name(&file)?;
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            let path = e.path();
            Some(DbBackupFile {
                database: dump_database_of(engine, &read_head(&path)).unwrap_or(name_db),
                engine,
                taken: format!("{date} {}:{}:{}", &time[..2], &time[2..4], &time[4..]),
                kind: kind.as_str().into(),
                bytes: meta.len(),
                path: win_path(&path),
                file,
            })
        })
        .collect();
    out.sort_by(|a, b| b.taken.cmp(&a.taken).then_with(|| b.file.cmp(&a.file)));
    out
}

/// A file in `backups\db`, by name only (no folders, no other files).
fn backup_file(state: &AppState, file: &str) -> CmdResult<PathBuf> {
    if file.contains(['/', '\\', ':']) || file.starts_with('.') || parse_backup_name(file).is_none()
    {
        return Err(CmdError::invalid(format!(
            "{file} is not a Pilotlight database backup"
        )));
    }
    let path = backups_dir(state).join(file);
    if !path.is_file() {
        return Err(CmdError::not_found(format!("no backup named {file}")));
    }
    Ok(path)
}

pub fn delete_backup(state: &AppState, file: &str) -> CmdResult<()> {
    let path = backup_file(state, file)?;
    std::fs::remove_file(&path)?;
    Ok(())
}

/// A dump of one database into `backups\db`: mysqldump (schema, data, routines, events,
/// triggers) or pg_dump. Either recreates the database itself when restored.
pub fn backup(state: &AppState, engine: DbEngine, name: &str) -> CmdResult<DbBackup> {
    let conn = connect(state, engine)?;
    if !conn.existing()?.iter().any(|d| d == name) {
        return Err(CmdError::not_found(format!("no database named {name}")));
    }
    backup_with(
        state,
        &conn,
        name,
        BackupKind::Manual,
        &AtomicBool::new(false),
        DUMP_TIMEOUT,
    )
}

fn backup_with(
    state: &AppState,
    conn: &Server,
    name: &str,
    kind: BackupKind,
    cancel: &AtomicBool,
    timeout: Duration,
) -> CmdResult<DbBackup> {
    let engine = conn.engine();
    let dir = backups_dir(state);
    std::fs::create_dir_all(&dir)?;
    let (date, time) = crate::actions::run::local_now();
    let mut path = dir.join(backup_name(engine, name, &date, &time, kind));
    let mut n = 2;
    while path.exists() {
        path = dir.join(backup_name(
            engine,
            name,
            &date,
            &format!("{time}-{n}"),
            kind,
        ));
        n += 1;
    }
    let part = path.with_extension("sql.part");
    let mut c = conn.dump_cmd(name, &part)?;
    let tool = conn.dump_tool();
    let mut err = String::new();
    let result = crate::util::stream::run(&mut c, timeout, cancel, &mut |l| {
        err.push_str(&l);
        err.push('\n');
    });
    match result {
        Ok(o) if o.success() && part.is_file() => {
            std::fs::rename(&part, &path)?;
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            Ok(DbBackup {
                path: win_path(&path),
                bytes,
            })
        }
        other => {
            let _ = std::fs::remove_file(&part);
            Err(CmdError::Io(match other {
                Err(e) => format!("cannot start {tool}: {e}"),
                Ok(o) if o.cancelled => "the backup was stopped".into(),
                Ok(o) if o.timed_out => {
                    format!("{tool} did not finish within {} s", timeout.as_secs())
                }
                Ok(_) => format!("{tool} failed: {}", conn.client_error(&err)),
            }))
        }
    }
}

/// Drops a database. `confirm` must be its name typed again. With `backup_first` a dump is
/// made first, and nothing is dropped if the dump fails.
pub fn drop_db(
    state: &AppState,
    engine: DbEngine,
    name: &str,
    confirm: &str,
    backup_first: bool,
) -> CmdResult<Option<DbBackup>> {
    if confirm != name {
        return Err(CmdError::invalid("type the database's name to confirm"));
    }
    if is_system(engine, name) {
        return Err(CmdError::invalid(format!(
            "{name} is a system database; Pilotlight never drops it"
        )));
    }
    let conn = connect(state, engine)?;
    if !conn.existing()?.iter().any(|d| d == name) {
        return Err(CmdError::not_found(format!("no database named {name}")));
    }
    let backup = if backup_first {
        Some(backup_with(
            state,
            &conn,
            name,
            BackupKind::BeforeDrop,
            &AtomicBool::new(false),
            DUMP_TIMEOUT,
        )?)
    } else {
        None
    };
    conn.drop(name)?;
    Ok(backup)
}

/// Puts a database back as a backup has it, on the server the file came from. The current
/// database is dumped first (unless `backup_first` is off), then dropped, so tables made since
/// the backup do not linger, and the dump is fed to the client; it creates the database itself.
pub fn restore(state: &AppState, file: &str, backup_first: bool) -> CmdResult<RestoreResult> {
    let path = backup_file(state, file)?;
    let (engine, ..) = parse_backup_name(file)
        .ok_or_else(|| CmdError::invalid(format!("{file} is not a Pilotlight database backup")))?;
    let database = dump_database_of(engine, &read_head(&path)).ok_or_else(|| {
        CmdError::invalid(format!(
            "{file} does not create a database (not a one-database dump)"
        ))
    })?;
    if is_system(engine, &database) {
        return Err(CmdError::invalid(format!(
            "{database} is a system database; Pilotlight does not restore it"
        )));
    }
    let conn = connect(state, engine)?;
    let exists = conn.existing()?.iter().any(|d| d == &database);
    let backup = if exists && backup_first {
        Some(backup_with(
            state,
            &conn,
            &database,
            BackupKind::BeforeRestore,
            &AtomicBool::new(false),
            DUMP_TIMEOUT,
        )?)
    } else {
        None
    };
    if exists {
        conn.drop(&database)?;
    }
    let kept = backup
        .as_ref()
        .map(|b| format!(" The database as it was is in {}.", b.path))
        .unwrap_or_default();
    match conn.load(&path) {
        Ok(()) => Ok(RestoreResult { database, backup }),
        Err(e) => Err(CmdError::Io(format!(
            "the restore stopped part way: {e}.{kept}"
        ))),
    }
}

/// What one automatic backup run did.
#[derive(Debug, Default)]
pub struct AutoReport {
    /// Lines for the schedule's log.
    pub lines: Vec<String>,
    /// The first failure, when any database failed.
    pub error: Option<String>,
    pub cancelled: bool,
}

/// The automatic backups of `db` on `engine`, newest first.
fn autos_of(list: &[DbBackupFile], engine: DbEngine, db: &str) -> Vec<DbBackupFile> {
    list.iter()
        .filter(|b| b.kind == BackupKind::Auto.as_str() && b.engine == engine && b.database == db)
        .cloned()
        .collect()
}

/// The automatic files beyond the newest `keep` (pure).
pub fn to_prune(autos_newest_first: &[DbBackupFile], keep: u32) -> &[DbBackupFile] {
    autos_newest_first
        .get(keep.max(1) as usize..)
        .unwrap_or(&[])
}

/// Whether a new dump holds the same data as the last automatic one.
fn unchanged(last: &DbBackupFile, new: &DbBackup) -> bool {
    if last.bytes != new.bytes {
        return false;
    }
    match (std::fs::read(&last.path), std::fs::read(&new.path)) {
        (Ok(a), Ok(b)) if a == b => true,
        (Ok(a), Ok(b)) => {
            postgres::same_dump(&String::from_utf8_lossy(&a), &String::from_utf8_lossy(&b))
        }
        _ => false,
    }
}

/// Dumps every user database on each server the stack has, keeps a new file only when the
/// database changed since its last automatic backup, and deletes automatic backups beyond the
/// newest `keep`. A stopped server is not a failure: nothing can have changed.
pub fn auto_backup(state: &AppState, cancel: &AtomicBool, deadline: Instant) -> AutoReport {
    let mut r = AutoReport::default();
    let all = engines(state);
    let several = all.len() > 1;
    for engine in all {
        if r.cancelled {
            break;
        }
        let label = engine_label(engine);
        let tag = |db: &str| {
            if several {
                format!("{label} {db}")
            } else {
                db.to_string()
            }
        };
        let (server, conn) = probe_engine(state, engine);
        let Some(conn) = conn else {
            match server.state {
                DbServerState::Stopped => r.lines.push(format!(
                    "{label} is stopped, so nothing changed; nothing to back up."
                )),
                DbServerState::NoServer if engine == DbEngine::Mysql => {
                    r.lines.push("No MySQL is installed.".into())
                }
                _ => {
                    r.lines.push(format!("{label}: {}", server.detail));
                    r.error.get_or_insert(format!("{label}: {}", server.detail));
                }
            }
            continue;
        };
        let dbs: Vec<String> = match conn.existing() {
            Ok(d) => d.into_iter().filter(|n| !is_system(engine, n)).collect(),
            Err(e) => {
                r.error.get_or_insert(format!("{label}: {e}"));
                continue;
            }
        };
        if dbs.is_empty() {
            r.lines.push(format!("{label}: no user databases."));
            continue;
        }
        let keep = state.cfg().prefs.db_backup_keep.max(1);
        for db in dbs {
            if cancel.load(Ordering::SeqCst) {
                r.cancelled = true;
                break;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                r.error.get_or_insert_with(|| {
                    "ran out of time before every database was backed up".into()
                });
                r.cancelled = true;
                break;
            }
            let name = tag(&db);
            let before = autos_of(&list_backups(state), engine, &db);
            match backup_with(state, &conn, &db, BackupKind::Auto, cancel, left) {
                Err(e) => {
                    r.lines.push(format!("{name}: {e}"));
                    if cancel.load(Ordering::SeqCst) {
                        r.cancelled = true;
                        break;
                    }
                    r.error.get_or_insert_with(|| format!("{name}: {e}"));
                }
                Ok(b) => {
                    if before.first().is_some_and(|last| unchanged(last, &b)) {
                        let _ = std::fs::remove_file(&b.path);
                        r.lines
                            .push(format!("{name}: unchanged since {}", before[0].taken));
                        continue;
                    }
                    r.lines
                        .push(format!("{name}: {} ({} bytes)", b.path, b.bytes));
                    let now = autos_of(&list_backups(state), engine, &db);
                    for old in to_prune(&now, keep) {
                        match std::fs::remove_file(&old.path) {
                            Ok(()) => r
                                .lines
                                .push(format!("{name}: removed the old backup {}", old.file)),
                            Err(e) => r
                                .lines
                                .push(format!("{name}: cannot remove {}: {e}", old.file)),
                        }
                    }
                }
            }
        }
    }
    r
}

/// Starts Pilotlight's database service and waits until it answers.
pub fn start_server(state: &AppState, engine: DbEngine) -> CmdResult<()> {
    match engine {
        DbEngine::Mysql => {
            let svc = state.service(mysql::SERVICE)?;
            lifecycle::start(state, mysql::SERVICE)?;
            mysql::wait_running(
                state,
                Duration::from_millis(svc.start_timeout_ms.max(10_000) + 5_000),
            )
        }
        DbEngine::Postgresql => postgres::start_server(state),
    }
}

// ---- Adminer and DBeaver ------------------------------------------------------------------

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
fn enc(s: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_values_unescape() {
        assert_eq!(unescape_batch(r"a\tb\nc\\d\0"), "a\tb\nc\\d\0");
        assert_eq!(unescape_batch("plain"), "plain");
        assert_eq!(unescape_batch("end\\"), "end\\");
    }

    #[test]
    fn listing_parses_rows() {
        let out = "information_schema\t79\t0\nmy-app\t12\t180224\nweird\\tname\t0\t0\n";
        assert_eq!(
            parse_listing(out),
            vec![
                ("information_schema".into(), 79, 0),
                ("my-app".into(), 12, 180_224),
                ("weird\tname".into(), 0, 0)
            ]
        );
        // MySQL can print the SUM as a decimal
        assert_eq!(
            parse_listing("a\t1\t16384.0000\n"),
            vec![("a".into(), 1, 16_384)]
        );
    }

    #[test]
    fn names_are_checked() {
        let my = DbEngine::Mysql;
        assert!(validate_new_name(my, "my_app-2").is_ok());
        assert!(validate_new_name(my, "").is_err());
        assert!(validate_new_name(my, "a b").is_err());
        assert!(validate_new_name(my, "x`; DROP").is_err());
        assert!(validate_new_name(my, "MySQL").is_err());
        assert!(validate_new_name(my, &"a".repeat(65)).is_err());
        assert!(validate_new_name(my, &"a".repeat(64)).is_ok());
        let pg = DbEngine::Postgresql;
        assert!(
            validate_new_name(pg, "mysql").is_ok(),
            "only MySQL's system names are MySQL's"
        );
        assert!(
            validate_new_name(pg, "postgres").is_err()
                && validate_new_name(pg, "Template1").is_err()
        );
        assert!(
            validate_new_name(pg, &"a".repeat(64)).is_err(),
            "PostgreSQL names stop at 63"
        );
        assert!(validate_new_name(pg, "x\"; DROP").is_err());
    }

    #[test]
    fn identifiers_are_quoted() {
        assert_eq!(quote_ident("my-app"), "`my-app`");
        assert_eq!(quote_ident("a`b"), "`a``b`");
    }

    #[test]
    fn products_are_named() {
        assert_eq!(product("12.3.3-MariaDB"), ("MariaDB 12.3.3".into(), true));
        assert_eq!(product("8.3.0\n"), ("MySQL 8.3.0".into(), false));
        assert_eq!(
            product("10.11.6-MariaDB-log"),
            ("MariaDB 10.11.6".into(), true)
        );
    }

    #[test]
    fn client_errors_skip_warnings() {
        let err = "WARNING: option --ssl-verify-server-cert is disabled, because of an insecure passwordless login.\nERROR 1007 (HY000) at line 1: Can't create database 'a'; database exists\n";
        assert_eq!(
            client_error(err),
            "ERROR 1007 (HY000) at line 1: Can't create database 'a'; database exists"
        );
        assert_eq!(
            client_error("mysql: [Warning] Using a password\nsomething else"),
            "something else"
        );
        assert_eq!(client_error(""), "mysql.exe failed without a message");
    }

    #[test]
    fn site_settings_must_point_here() {
        let my = DbEngine::Mysql;
        assert_eq!(site_db_problem(my, "127.0.0.1", Some(3306), 3306), None);
        assert_eq!(site_db_problem(my, "localhost", None, 3307), None);
        assert_eq!(site_db_problem(my, "", None, 3306), None);
        assert_eq!(
            site_db_problem(my, "127.0.0.1", Some(3306), 3307).unwrap(),
            "DB_PORT is 3306; Pilotlight's MySQL is on 3307"
        );
        assert!(site_db_problem(my, "db.example.com", Some(3306), 3306)
            .unwrap()
            .contains("db.example.com"));
        assert_eq!(
            site_db_problem(DbEngine::Postgresql, "127.0.0.1", Some(5433), 5432).unwrap(),
            "DB_PORT is 5433; Pilotlight's PostgreSQL is on 5432"
        );
        assert_eq!(engine_of_connection("pgsql"), Some(DbEngine::Postgresql));
        assert_eq!(engine_of_connection(" MariaDB"), Some(DbEngine::Mysql));
        assert_eq!(engine_of_connection("sqlite"), None);
    }

    #[test]
    fn backup_names_are_safe() {
        assert_eq!(
            backup_name(
                DbEngine::Mysql,
                "my-app",
                "2026-11-15",
                "183000",
                BackupKind::Manual
            ),
            "my-app-2026-11-15-183000.sql"
        );
        assert_eq!(
            backup_name(DbEngine::Mysql, "a/b:c", "d", "t", BackupKind::Auto),
            "a_b_c-d-t-auto.sql"
        );
        assert_eq!(
            backup_name(
                DbEngine::Postgresql,
                "shop",
                "2026-11-20",
                "090000",
                BackupKind::BeforeDrop
            ),
            "shop-2026-11-20-090000-before-drop.pg.sql"
        );
    }

    #[test]
    fn backup_names_parse_back() {
        let p = |f: &str| parse_backup_name(f).map(|(_, d, day, t, k)| (d, day, t, k.as_str()));
        assert_eq!(
            p("my-app-2026-11-15-183000.sql"),
            Some((
                "my-app".into(),
                "2026-11-15".into(),
                "183000".into(),
                "manual"
            ))
        );
        assert_eq!(
            p("my-app-2026-11-15-183000-auto.sql"),
            Some((
                "my-app".into(),
                "2026-11-15".into(),
                "183000".into(),
                "auto"
            ))
        );
        assert_eq!(
            p("x-2026-11-15-183000-2-before-restore.sql"),
            Some((
                "x".into(),
                "2026-11-15".into(),
                "183000".into(),
                "beforeRestore"
            ))
        );
        assert_eq!(
            p("db-1-2026-01-02-030405-before-drop.sql").unwrap().0,
            "db-1"
        );
        for engine in [DbEngine::Mysql, DbEngine::Postgresql] {
            for kind in BackupKind::ALL {
                let name = backup_name(engine, "shop_2", "2026-02-28", "235959", kind);
                assert_eq!(
                    parse_backup_name(&name).map(|x| (x.0, x.1, x.4)),
                    Some((engine, "shop_2".to_string(), kind)),
                    "{name}"
                );
            }
        }
        assert_eq!(
            p("shop-2026-11-20-090000-auto.pg.sql"),
            Some(("shop".into(), "2026-11-20".into(), "090000".into(), "auto"))
        );
        assert_eq!(p("mysql-2026-11-15-183000.sql.part"), None);
        assert_eq!(p("notes.sql"), None);
        assert_eq!(p("-2026-11-15-183000.sql"), None);
    }

    #[test]
    fn dumps_name_their_database() {
        let head = "-- MariaDB dump 10.19\n--\n-- Host: 127.0.0.1    Database: my-app\n\nCREATE DATABASE /*!32312 IF NOT EXISTS*/ `my-app` /*!40100 DEFAULT CHARACTER SET utf8mb4 */;\n\nUSE `my-app`;\n";
        assert_eq!(dump_database(head).as_deref(), Some("my-app"));
        assert_eq!(
            dump_database("CREATE DATABASE /*!32312 IF NOT EXISTS*/ `a``b` ;").as_deref(),
            Some("a`b")
        );
        assert_eq!(
            dump_database("-- just tables\nCREATE TABLE `t` (id int);"),
            None
        );
    }

    #[test]
    fn only_the_oldest_automatic_backups_go() {
        let f = |n: &str| DbBackupFile {
            file: n.into(),
            path: n.into(),
            engine: DbEngine::Mysql,
            database: "a".into(),
            kind: "auto".into(),
            taken: n.into(),
            bytes: 1,
        };
        let list = [f("5"), f("4"), f("3"), f("2"), f("1")];
        assert_eq!(
            to_prune(&list, 3)
                .iter()
                .map(|b| b.file.as_str())
                .collect::<Vec<_>>(),
            ["2", "1"]
        );
        assert!(to_prune(&list, 5).is_empty());
        assert!(to_prune(&list, 9).is_empty());
        assert_eq!(to_prune(&list, 0).len(), 4, "always keeps one");
    }

    /// Live: a scratch stack made by `install::tests::live_serve` (MariaDB on port 3307), its
    /// `home` and `stack` folders reused. Starts and stops only that MariaDB; no hosts, no sites apply.
    /// `PILOTLIGHT_LIVE_SERVE=<that folder> cargo test live_databases -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_databases() {
        use crate::config::AppPaths;
        let base = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
        let paths = AppPaths::from_home(base.join("home"), false);
        let cfg = crate::config::load(&paths).unwrap();
        let state = AppState::new(paths, cfg);
        assert_eq!(
            probe(&state).0.state,
            DbServerState::Stopped,
            "starts stopped"
        );

        start_server(&state, DbEngine::Mysql).unwrap();
        // leftovers of an earlier run that failed part way
        for db in ["dbdemo_app", "pilotlight-live_b"] {
            let _ = drop_db(&state, DbEngine::Mysql, db, db, false);
        }
        let s = status(&state, DbEngine::Mysql);
        println!("server: {:?}", s.server);
        assert_eq!(s.server.state, DbServerState::Ok);
        assert!(!s.server.external);
        assert!(s.databases.iter().any(|d| d.name == "mysql" && d.system));

        // a site whose .env names a missing database
        let site = state.root().join("www").join("dbdemo");
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(
            site.join(".env"),
            "DB_CONNECTION=mysql\nDB_HOST=127.0.0.1\nDB_PORT=3307\nDB_DATABASE=dbdemo_app\n",
        )
        .unwrap();
        let mut failures = Vec::new();
        let mut check = |what: &str, ok: bool| {
            println!("{} {what}", if ok { "ok  " } else { "FAIL" });
            if !ok {
                failures.push(what.to_string());
            }
        };
        let s = status(&state, DbEngine::Mysql);
        check(
            "site listed as missing its database",
            s.sites
                .iter()
                .any(|x| x.site == "dbdemo" && !x.exists && x.problem.is_none()),
        );
        check(
            "create for site",
            create_for_site(&state, "dbdemo").ok().as_deref() == Some("dbdemo_app"),
        );
        check(
            "create for site again is a no-op",
            create_for_site(&state, "dbdemo").is_ok(),
        );
        let s = status(&state, DbEngine::Mysql);
        check(
            "database shows its site",
            s.databases
                .iter()
                .any(|d| d.name == "dbdemo_app" && d.sites == ["dbdemo.test"]),
        );

        check(
            "create",
            create(&state, DbEngine::Mysql, "pilotlight-live_b").is_ok(),
        );
        check(
            "create duplicate refused",
            create(&state, DbEngine::Mysql, "pilotlight-live_b").is_err(),
        );
        check(
            "bad name refused",
            create(&state, DbEngine::Mysql, "a b").is_err(),
        );
        let server = connect(&state, DbEngine::Mysql).unwrap();
        let Server::My(conn) = &server else {
            panic!("not MySQL")
        };
        conn.query("CREATE TABLE `pilotlight-live_b`.t (id INT PRIMARY KEY, v VARCHAR(20)); INSERT INTO `pilotlight-live_b`.t VALUES (1, 'kept')").unwrap();
        let s = status(&state, DbEngine::Mysql);
        check(
            "table counted",
            s.databases
                .iter()
                .any(|d| d.name == "pilotlight-live_b" && d.tables == 1),
        );

        let b = backup(&state, DbEngine::Mysql, "pilotlight-live_b");
        println!("backup: {b:?}");
        let dump = b
            .as_ref()
            .map(|b| std::fs::read_to_string(&b.path).unwrap_or_default())
            .unwrap_or_default();
        check(
            "backup has the schema and rows",
            dump.contains("CREATE DATABASE") && dump.contains("'kept'"),
        );

        // automatic backups: a new file only when the database changed, the oldest pruned
        let autos =
            |state: &AppState| autos_of(&list_backups(state), DbEngine::Mysql, "pilotlight-live_b");
        let never = AtomicBool::new(false);
        let deadline = || Instant::now() + Duration::from_secs(300);
        let before = autos(&state).len();
        let r = auto_backup(&state, &never, deadline());
        println!("auto: {:?}", r);
        check(
            "auto backup ran",
            r.error.is_none() && autos(&state).len() == before + 1,
        );
        let r = auto_backup(&state, &never, deadline());
        println!("auto again: {:?}", r.lines);
        check(
            "unchanged database is not dumped again",
            autos(&state).len() == before + 1
                && r.lines
                    .iter()
                    .any(|l| l.starts_with("pilotlight-live_b: unchanged")),
        );
        let first_auto = autos(&state)[0].clone();
        state.cfg_mut().prefs.db_backup_keep = 1;
        conn.query("INSERT INTO `pilotlight-live_b`.t VALUES (2, 'later'); CREATE TABLE `pilotlight-live_b`.extra (id INT)").unwrap();
        let r = auto_backup(&state, &never, deadline());
        println!("auto after a change: {:?}", r.lines);
        let now = autos(&state);
        check(
            "changed database dumped, older automatic one pruned",
            now.len() == 1 && now[0].file != first_auto.file,
        );
        state.cfg_mut().prefs.db_backup_keep = 5;
        let first_auto = backup(&state, DbEngine::Mysql, "pilotlight-live_b").unwrap();
        // restore the hand-made dump (two rows, the extra table) after more changes
        conn.query(
            "DELETE FROM `pilotlight-live_b`.t; CREATE TABLE `pilotlight-live_b`.newer (id INT)",
        )
        .unwrap();
        let file = first_auto.path.rsplit('\\').next().unwrap().to_string();
        let restored = restore(&state, &file, true);
        println!("restore: {restored:?}");
        check(
            "restore made a before-restore backup",
            restored.as_ref().is_ok_and(|r| {
                r.backup
                    .as_ref()
                    .is_some_and(|b| b.path.ends_with("-before-restore.sql"))
            }),
        );
        check(
            "restored rows",
            conn.query("SELECT COUNT(*) FROM `pilotlight-live_b`.t")
                .unwrap_or_default()
                .trim()
                == "2",
        );
        check(
            "tables made after the backup are gone",
            !conn
                .query("SHOW TABLES FROM `pilotlight-live_b`")
                .unwrap_or_default()
                .contains("newer"),
        );
        check(
            "restore refuses a path",
            restore(&state, "..\\pilotlight.json", false).is_err(),
        );
        check(
            "drop needs the typed name",
            drop_db(
                &state,
                DbEngine::Mysql,
                "pilotlight-live_b",
                "pilotlight-live",
                false,
            )
            .is_err(),
        );
        check(
            "system database refused",
            drop_db(&state, DbEngine::Mysql, "mysql", "mysql", false).is_err(),
        );
        let dropped = drop_db(
            &state,
            DbEngine::Mysql,
            "pilotlight-live_b",
            "pilotlight-live_b",
            true,
        );
        println!("drop: {dropped:?}");
        check("drop with backup", matches!(dropped, Ok(Some(_))));
        check(
            "dropped",
            !server
                .existing()
                .unwrap()
                .iter()
                .any(|d| d == "pilotlight-live_b"),
        );
        // restore the first dump: it recreates the database itself
        let file = b
            .as_ref()
            .unwrap()
            .path
            .rsplit('\\')
            .next()
            .unwrap()
            .to_string();
        let r = restore(&state, &file, true);
        check(
            "restore a dropped database",
            r.as_ref().is_ok_and(|r| r.backup.is_none()),
        );
        check(
            "restored rows",
            conn.query("SELECT v FROM `pilotlight-live_b`.t")
                .unwrap_or_default()
                .trim()
                == "kept",
        );
        for b in list_backups(&state).iter().filter(|b| {
            b.kind == "auto" || b.database == "pilotlight-live_b" || b.database == "dbdemo_app"
        }) {
            delete_backup(&state, &b.file).unwrap();
        }
        check(
            "clean up",
            drop_db(
                &state,
                DbEngine::Mysql,
                "pilotlight-live_b",
                "pilotlight-live_b",
                false,
            )
            .is_ok()
                && drop_db(&state, DbEngine::Mysql, "dbdemo_app", "dbdemo_app", false).is_ok(),
        );
        std::fs::remove_dir_all(&site).unwrap();

        lifecycle::stop(&state, mysql::SERVICE).unwrap();
        check(
            "stopped again",
            probe(&state).0.state == DbServerState::Stopped,
        );
        assert!(failures.is_empty(), "failed: {failures:?}");
    }

    #[test]
    fn adminer_links() {
        let b = "http://adminer.test:8089/";
        // no password: Pilotlight's index.php logs in from the link
        assert_eq!(
            adminer_link(b, DbEngine::Mysql, 3307, "root", false, None),
            "http://adminer.test:8089/?pilotlight=server&host=127.0.0.1%3A3307&user=root"
        );
        assert_eq!(
            adminer_link(b, DbEngine::Postgresql, 5432, "postgres", false, Some("kl_pg")),
            "http://adminer.test:8089/?pilotlight=pgsql&host=127.0.0.1%3A5432&user=postgres&db=kl_pg"
        );
        // a password never goes in the link: Adminer's own form opens, filled in
        let with_pw = adminer_link(b, DbEngine::Mysql, 3306, "dev user", true, Some("a&b"));
        assert_eq!(
            with_pw,
            "http://adminer.test:8089/?server=127.0.0.1%3A3306&username=dev%20user&db=a%26b"
        );
        assert!(!with_pw.contains("pilotlight="));
    }

    #[test]
    fn dbeaver_command_line() {
        let a = dbeaver_args("MariaDB", 3307, ("root", ""), Some("app"));
        assert_eq!(a[..3], ["-nosplash", "-bringToFront", "-con"]);
        assert_eq!(a[3], "driver=MariaDB|host=127.0.0.1|port=3307|user=root|database=app|name=Pilotlight MariaDB|connect=true");
        assert!(dbeaver_args("MySQL", 3306, ("root", "pw"), None)[3].contains("|password=pw|"));
    }

    #[test]
    fn heidisql_command_line() {
        let login = ("root".to_string(), String::new());
        assert_eq!(
            heidisql_args(3307, &login, None),
            [
                "--nettype=0",
                "--host=127.0.0.1",
                "--port=3307",
                "--user=root"
            ]
        );
        let login = ("dev".to_string(), "pw".to_string());
        assert_eq!(
            heidisql_args(3306, &login, Some("app")).last().unwrap(),
            "--databases=app"
        );
        assert!(heidisql_args(3306, &login, None).contains(&"--password=pw".to_string()));
    }
}
