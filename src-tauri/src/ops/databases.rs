//! The Databases page: what Kiln's MySQL/MariaDB server holds, and creating, dropping and
//! backing up databases through the stack's own `mysql.exe` / `mysqldump.exe` with the login
//! from Settings. Also the server probe the new-site wizard uses.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::error::{CmdError, CmdResult};
use crate::ops::new_site::capture_split;
use crate::ops::{lifecycle, mysql, sites as site_ops, win_path};
use crate::state::AppState;
use crate::types::{DatabasesState, DbBackup, DbInfo, DbServer, DbServerState, ServiceState, SiteDb};

/// Shown, never dropped.
pub const SYSTEM_DBS: &[&str] = &["information_schema", "mysql", "performance_schema", "sys"];
const QUERY_TIMEOUT: Duration = Duration::from_secs(15);
const DUMP_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// How to reach the server once it answered.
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
            None => Err(CmdError::Io(format!("MySQL did not answer within {} s", QUERY_TIMEOUT.as_secs()))),
        }
    }

    fn dump_exe(&self) -> Option<PathBuf> {
        dump_exe(&self.client)
    }
}

fn dump_exe(client: &Path) -> Option<PathBuf> {
    let dir = client.parent()?;
    ["mysqldump.exe", "mariadb-dump.exe"].iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

/// The useful line of a mysql.exe failure: the `ERROR ...` line, without the client's
/// warnings (MariaDB's client warns about SSL on every passwordless login). Pure.
pub fn client_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines
        .iter()
        .find(|l| l.starts_with("ERROR"))
        .or_else(|| lines.iter().find(|l| !l.starts_with("WARNING") && !l.contains("[Warning]")))
        .map_or_else(|| "mysql.exe failed without a message".to_string(), |l| l.to_string())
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

/// A name Kiln will create: letters, digits, `_`, `-` and `$`, at most 64 characters. Pure.
pub fn validate_new_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("enter a name".into());
    }
    if name.chars().count() > 64 {
        return Err("at most 64 characters".into());
    }
    if let Some(c) = name.chars().find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '$'))) {
        return Err(format!("{c:?} is not allowed; use letters, digits, _ and -"));
    }
    if SYSTEM_DBS.contains(&name.to_ascii_lowercase().as_str()) {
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

/// Asks the server who it is with the Settings login. Returns the wire status and, when it
/// answered, a connection to use.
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
                format!("{label} answers on port {port}, but Kiln did not start it (another server owns the port)")
            };
            server.version = Some(label);
            (server, Some(Conn { client, port, login, mariadb }))
        }
        Some((false, _, err)) if err.contains("Access denied") => {
            server.state = DbServerState::Login;
            server.detail = if login.1.is_empty() {
                format!("{} needs a password; enter the MySQL login", login.0)
            } else {
                format!("the password for {} was refused; check the MySQL login", login.0)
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

/// A site's database settings from its .env, when it uses MySQL/MariaDB: (database, host, port).
fn site_db_env(site: &Path) -> Option<(String, String, Option<u16>)> {
    let text = crate::ops::artisan::read_env(site)?;
    let v = |k| crate::ops::artisan::env_value(&text, k).unwrap_or_default();
    if !matches!(v("DB_CONNECTION").to_ascii_lowercase().as_str(), "mysql" | "mariadb") {
        return None;
    }
    let db = v("DB_DATABASE");
    (!db.is_empty()).then(|| (db, v("DB_HOST"), v("DB_PORT").trim().parse().ok()))
}

/// Why a site's DB settings don't point at Kiln's server, if they don't. Pure.
pub fn site_db_problem(host: &str, port: Option<u16>, ours: u16) -> Option<String> {
    let h = host.trim().to_ascii_lowercase();
    if !(h.is_empty() || h == "127.0.0.1" || h == "localhost" || h == "::1") {
        return Some(format!("DB_HOST is {host}, not this PC"));
    }
    match port {
        Some(p) if p != ours => Some(format!("DB_PORT is {p}; Kiln's MySQL is on {ours}")),
        _ => None,
    }
}

/// Everything the Databases page shows.
pub fn status(state: &AppState) -> DatabasesState {
    let (server, conn) = probe(state);
    let backups_dir = win_path(&backups_dir(state));
    let mut databases = Vec::new();
    let mut listing_error = None;
    if let Some(conn) = &conn {
        // MySQL 8 caches table statistics for a day; ask for fresh sizes (MariaDB has no such variable)
        let sql = if conn.mariadb { LISTING.to_string() } else { format!("SET SESSION information_schema_stats_expiry = 0; {LISTING}") };
        match conn.query(&sql) {
            Ok(out) => {
                databases = parse_listing(&out)
                    .into_iter()
                    .map(|(name, tables, bytes)| DbInfo { system: SYSTEM_DBS.contains(&name.to_ascii_lowercase().as_str()), name, tables, bytes, sites: Vec::new() })
                    .collect()
            }
            Err(e) => listing_error = Some(e.to_string()),
        }
    }
    let mut sites = Vec::new();
    for f in site_ops::found(state) {
        let Some((database, host, port)) = site_db_env(&f.path) else { continue };
        let problem = site_db_problem(&host, port, server.port);
        let exists = problem.is_none() && databases.iter().any(|d| d.name.eq_ignore_ascii_case(&database));
        if problem.is_none() {
            if let Some(d) = databases.iter_mut().find(|d| d.name.eq_ignore_ascii_case(&database)) {
                d.sites.push(f.domain.clone());
            }
        }
        sites.push(SiteDb { site: f.name, domain: f.domain, database, exists, problem });
    }
    let mut server = server;
    if let Some(e) = listing_error {
        server.detail = format!("{}. Listing the databases failed: {e}", server.detail);
    }
    DatabasesState { server, databases, sites, backups_dir }
}

fn connect(state: &AppState) -> CmdResult<Conn> {
    let (server, conn) = probe(state);
    conn.ok_or(CmdError::Io(server.detail))
}

fn existing(conn: &Conn) -> CmdResult<Vec<String>> {
    Ok(conn.query("SELECT SCHEMA_NAME FROM information_schema.SCHEMATA")?.lines().map(unescape_batch).collect())
}

/// Creates an empty utf8mb4 database (Laravel's default collation).
pub fn create(state: &AppState, name: &str) -> CmdResult<()> {
    let name = name.trim();
    validate_new_name(name).map_err(CmdError::invalid)?;
    let conn = connect(state)?;
    if existing(&conn)?.iter().any(|d| d.eq_ignore_ascii_case(name)) {
        return Err(CmdError::invalid(format!("a database named {name} already exists")));
    }
    conn.query(&format!("CREATE DATABASE {} CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci", quote_ident(name)))?;
    Ok(())
}

/// Creates the database a site's .env names (DB_DATABASE), if it is missing.
pub fn create_for_site(state: &AppState, site: &str) -> CmdResult<String> {
    let f = site_ops::found(state).into_iter().find(|f| f.name == site).ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
    let (db, host, port) = site_db_env(&f.path).ok_or_else(|| CmdError::invalid(format!("{}'s .env does not use a MySQL database with a DB_DATABASE", f.domain)))?;
    let conn = connect(state)?;
    if let Some(p) = site_db_problem(&host, port, conn.port) {
        return Err(CmdError::invalid(format!("{}: {p}", f.domain)));
    }
    if existing(&conn)?.iter().any(|d| d.eq_ignore_ascii_case(&db)) {
        return Ok(db);
    }
    if db.contains('`') || db.chars().any(char::is_control) || db.chars().count() > 64 {
        return Err(CmdError::invalid(format!("DB_DATABASE {db:?} is not a name Kiln will create")));
    }
    conn.query(&format!("CREATE DATABASE {} CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci", quote_ident(&db)))?;
    Ok(db)
}

pub fn backups_dir(state: &AppState) -> PathBuf {
    state.paths.backups.join("db")
}

/// A backup file name: `<db>-<date>-<time>.sql`, with characters Windows refuses replaced. Pure.
pub fn backup_name(db: &str, date: &str, time: &str) -> String {
    let safe: String = db.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '$') { c } else { '_' }).collect();
    format!("{safe}-{date}-{time}.sql")
}

/// mysqldump of one database (schema, data, routines, events, triggers) into `backups\db`.
/// A restore is `mysql < file`: the dump creates the database itself.
pub fn backup(state: &AppState, name: &str) -> CmdResult<DbBackup> {
    let conn = connect(state)?;
    if !existing(&conn)?.iter().any(|d| d == name) {
        return Err(CmdError::not_found(format!("no database named {name}")));
    }
    backup_with(state, &conn, name)
}

fn backup_with(state: &AppState, conn: &Conn, name: &str) -> CmdResult<DbBackup> {
    let exe = conn.dump_exe().ok_or_else(|| CmdError::not_found(format!("no mysqldump.exe next to {}", win_path(&conn.client))))?;
    let dir = backups_dir(state);
    std::fs::create_dir_all(&dir)?;
    let (date, time) = crate::actions::run::local_now();
    let mut path = dir.join(backup_name(name, &date, &time));
    let mut n = 2;
    while path.exists() {
        path = dir.join(backup_name(name, &date, &format!("{time}-{n}")));
        n += 1;
    }
    let part = path.with_extension("sql.part");
    let mut c = Command::new(&exe);
    c.args(["-h", "127.0.0.1", "-P", &conn.port.to_string(), "-u", &conn.login.0]);
    c.args(["--single-transaction", "--routines", "--events", "--triggers", "--default-character-set=utf8mb4"]);
    c.arg(format!("--result-file={}", part.to_string_lossy()));
    c.args(["--databases", name]);
    if conn.login.1.is_empty() {
        c.env_remove("MYSQL_PWD");
    } else {
        c.env("MYSQL_PWD", &conn.login.1);
    }
    let result = capture_split(&mut c, DUMP_TIMEOUT);
    match result {
        Some((true, _, _)) if part.is_file() => {
            std::fs::rename(&part, &path)?;
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            Ok(DbBackup { path: win_path(&path), bytes })
        }
        other => {
            let _ = std::fs::remove_file(&part);
            Err(CmdError::Io(match other {
                Some((_, _, err)) => format!("mysqldump failed: {}", client_error(&err)),
                None => "mysqldump did not finish in time".into(),
            }))
        }
    }
}

/// Drops a database. `confirm` must be its name typed again. With `backup_first` a dump is
/// made first, and nothing is dropped if the dump fails.
pub fn drop_db(state: &AppState, name: &str, confirm: &str, backup_first: bool) -> CmdResult<Option<DbBackup>> {
    if confirm != name {
        return Err(CmdError::invalid("type the database's name to confirm"));
    }
    if SYSTEM_DBS.contains(&name.to_ascii_lowercase().as_str()) {
        return Err(CmdError::invalid(format!("{name} is a system database; Kiln never drops it")));
    }
    let conn = connect(state)?;
    if !existing(&conn)?.iter().any(|d| d == name) {
        return Err(CmdError::not_found(format!("no database named {name}")));
    }
    let backup = if backup_first { Some(backup_with(state, &conn, name)?) } else { None };
    conn.query(&format!("DROP DATABASE {}", quote_ident(name)))?;
    Ok(backup)
}

/// Starts Kiln's MySQL service and waits until it answers.
pub fn start_server(state: &AppState) -> CmdResult<()> {
    let svc = state.service(mysql::SERVICE)?;
    lifecycle::start(state, mysql::SERVICE)?;
    mysql::wait_running(state, Duration::from_millis(svc.start_timeout_ms.max(10_000) + 5_000))
}

/// `{root}\bin\heidisql\heidisql.exe` (Laragon ships it there).
pub fn heidisql_exe(state: &AppState) -> Option<PathBuf> {
    let p = state.root().join("bin").join("heidisql").join("heidisql.exe");
    p.is_file().then_some(p)
}

/// HeidiSQL's command line for a connection (optionally opening one database). Pure.
/// The password is on HeidiSQL's command line, which other local processes can read, like
/// Laragon does; with no password it is left off.
pub fn heidisql_args(port: u16, (user, password): &(String, String), database: Option<&str>) -> Vec<String> {
    let mut a = vec!["--nettype=0".to_string(), "--host=127.0.0.1".into(), format!("--port={port}"), format!("--user={user}")];
    if !password.is_empty() {
        a.push(format!("--password={password}"));
    }
    if let Some(db) = database {
        a.push(format!("--databases={db}"));
    }
    a
}

/// Opens HeidiSQL logged in to Kiln's server.
pub fn open_heidisql(state: &AppState, database: Option<&str>) -> CmdResult<()> {
    let exe = heidisql_exe(state).ok_or_else(|| CmdError::not_found("HeidiSQL is not installed in the stack's bin\\heidisql folder"))?;
    let (_, port) = mysql::client(state).ok_or_else(|| CmdError::not_found("no MySQL service is configured"))?;
    let mut c = Command::new(&exe);
    c.args(heidisql_args(port, &mysql::login(state), database));
    if let Some(dir) = exe.parent() {
        c.current_dir(dir);
    }
    c.spawn().map_err(|e| CmdError::win32(format!("cannot start HeidiSQL: {e}")))?;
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
            vec![("information_schema".into(), 79, 0), ("my-app".into(), 12, 180_224), ("weird\tname".into(), 0, 0)]
        );
        // MySQL can print the SUM as a decimal
        assert_eq!(parse_listing("a\t1\t16384.0000\n"), vec![("a".into(), 1, 16_384)]);
    }

    #[test]
    fn names_are_checked() {
        assert!(validate_new_name("my_app-2").is_ok());
        assert!(validate_new_name("").is_err());
        assert!(validate_new_name("a b").is_err());
        assert!(validate_new_name("x`; DROP").is_err());
        assert!(validate_new_name("MySQL").is_err());
        assert!(validate_new_name(&"a".repeat(65)).is_err());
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
        assert_eq!(product("10.11.6-MariaDB-log"), ("MariaDB 10.11.6".into(), true));
    }

    #[test]
    fn client_errors_skip_warnings() {
        let err = "WARNING: option --ssl-verify-server-cert is disabled, because of an insecure passwordless login.\nERROR 1007 (HY000) at line 1: Can't create database 'a'; database exists\n";
        assert_eq!(client_error(err), "ERROR 1007 (HY000) at line 1: Can't create database 'a'; database exists");
        assert_eq!(client_error("mysql: [Warning] Using a password\nsomething else"), "something else");
        assert_eq!(client_error(""), "mysql.exe failed without a message");
    }

    #[test]
    fn site_settings_must_point_here() {
        assert_eq!(site_db_problem("127.0.0.1", Some(3306), 3306), None);
        assert_eq!(site_db_problem("localhost", None, 3307), None);
        assert_eq!(site_db_problem("", None, 3306), None);
        assert_eq!(site_db_problem("127.0.0.1", Some(3306), 3307).unwrap(), "DB_PORT is 3306; Kiln's MySQL is on 3307");
        assert!(site_db_problem("db.example.com", Some(3306), 3306).unwrap().contains("db.example.com"));
    }

    #[test]
    fn backup_names_are_safe() {
        assert_eq!(backup_name("my-app", "2026-11-15", "183000"), "my-app-2026-11-15-183000.sql");
        assert_eq!(backup_name("a/b:c", "d", "t"), "a_b_c-d-t.sql");
    }

    /// Live: a scratch stack made by `install::tests::live_serve` (MariaDB on port 3307), its
    /// `home` and `stack` folders reused. Starts and stops only that MariaDB; no hosts, no sites apply.
    /// `KILN_LIVE_SERVE=<that folder> cargo test live_databases -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_databases() {
        use crate::config::AppPaths;
        let base = PathBuf::from(std::env::var("KILN_LIVE_SERVE").unwrap());
        let paths = AppPaths::from_home(base.join("home"), false);
        let cfg = crate::config::load(&paths).unwrap();
        let state = AppState::new(paths, cfg);
        assert_eq!(probe(&state).0.state, DbServerState::Stopped, "starts stopped");

        start_server(&state).unwrap();
        let s = status(&state);
        println!("server: {:?}", s.server);
        assert_eq!(s.server.state, DbServerState::Ok);
        assert!(!s.server.external);
        assert!(s.databases.iter().any(|d| d.name == "mysql" && d.system));

        // a site whose .env names a missing database
        let site = state.root().join("www").join("dbdemo");
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(site.join(".env"), "DB_CONNECTION=mysql\nDB_HOST=127.0.0.1\nDB_PORT=3307\nDB_DATABASE=dbdemo_app\n").unwrap();
        let mut failures = Vec::new();
        let mut check = |what: &str, ok: bool| {
            println!("{} {what}", if ok { "ok  " } else { "FAIL" });
            if !ok {
                failures.push(what.to_string());
            }
        };
        let s = status(&state);
        check("site listed as missing its database", s.sites.iter().any(|x| x.site == "dbdemo" && !x.exists && x.problem.is_none()));
        check("create for site", create_for_site(&state, "dbdemo").ok().as_deref() == Some("dbdemo_app"));
        check("create for site again is a no-op", create_for_site(&state, "dbdemo").is_ok());
        let s = status(&state);
        check("database shows its site", s.databases.iter().any(|d| d.name == "dbdemo_app" && d.sites == ["dbdemo.test"]));

        check("create", create(&state, "kiln-live_b").is_ok());
        check("create duplicate refused", create(&state, "kiln-live_b").is_err());
        check("bad name refused", create(&state, "a b").is_err());
        let conn = connect(&state).unwrap();
        conn.query("CREATE TABLE `kiln-live_b`.t (id INT PRIMARY KEY, v VARCHAR(20)); INSERT INTO `kiln-live_b`.t VALUES (1, 'kept')").unwrap();
        let s = status(&state);
        check("table counted", s.databases.iter().any(|d| d.name == "kiln-live_b" && d.tables == 1));

        let b = backup(&state, "kiln-live_b");
        println!("backup: {b:?}");
        let dump = b.as_ref().map(|b| std::fs::read_to_string(&b.path).unwrap_or_default()).unwrap_or_default();
        check("backup has the schema and rows", dump.contains("CREATE DATABASE") && dump.contains("'kept'"));

        check("drop needs the typed name", drop_db(&state, "kiln-live_b", "kiln-live", false).is_err());
        check("system database refused", drop_db(&state, "mysql", "mysql", false).is_err());
        let dropped = drop_db(&state, "kiln-live_b", "kiln-live_b", true);
        println!("drop: {dropped:?}");
        check("drop with backup", matches!(dropped, Ok(Some(_))));
        check("dropped", !existing(&conn).unwrap().iter().any(|d| d == "kiln-live_b"));
        // restore the dump: it recreates the database itself
        let mut c = mysql::cmd(&conn.client, conn.port, &conn.login, &format!("source {}", b.as_ref().unwrap().path.replace('\\', "/")));
        check("restore from the backup", capture_split(&mut c, QUERY_TIMEOUT).is_some_and(|r| r.0));
        check("restored rows", conn.query("SELECT v FROM `kiln-live_b`.t").unwrap_or_default().trim() == "kept");
        check("clean up", drop_db(&state, "kiln-live_b", "kiln-live_b", false).is_ok() && drop_db(&state, "dbdemo_app", "dbdemo_app", false).is_ok());
        std::fs::remove_dir_all(&site).unwrap();

        lifecycle::stop(&state, mysql::SERVICE).unwrap();
        check("stopped again", probe(&state).0.state == DbServerState::Stopped);
        assert!(failures.is_empty(), "failed: {failures:?}");
    }

    #[test]
    fn heidisql_command_line() {
        let login = ("root".to_string(), String::new());
        assert_eq!(heidisql_args(3307, &login, None), ["--nettype=0", "--host=127.0.0.1", "--port=3307", "--user=root"]);
        let login = ("dev".to_string(), "pw".to_string());
        assert_eq!(heidisql_args(3306, &login, Some("app")).last().unwrap(), "--databases=app");
        assert!(heidisql_args(3306, &login, None).contains(&"--password=pw".to_string()));
    }
}
