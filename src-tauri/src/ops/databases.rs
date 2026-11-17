//! The Databases page: what Kiln's MySQL/MariaDB server holds, and creating, dropping and
//! backing up databases through the stack's own `mysql.exe` / `mysqldump.exe` with the login
//! from Settings. Also the server probe the new-site wizard uses.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::error::{CmdError, CmdResult};
use crate::ops::new_site::{capture_split, capture_split_input};
use crate::ops::{lifecycle, mysql, sites as site_ops, win_path};
use crate::state::AppState;
use crate::types::{DatabasesState, DbBackup, DbBackupFile, DbInfo, DbServer, DbServerState, RestoreResult, ServiceState, SiteDb};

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
    DatabasesState { server, databases, sites, backups_dir, backups: list_backups(state), backup_keep: state.cfg().prefs.db_backup_keep.max(1) }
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

/// Why a backup was made; it is part of the file name, so the list and the automatic clean-up
/// can tell them apart. Only automatic ones are ever deleted by Kiln.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupKind {
    Manual,
    Auto,
    BeforeRestore,
    BeforeDrop,
}

impl BackupKind {
    const ALL: [BackupKind; 4] = [BackupKind::Manual, BackupKind::Auto, BackupKind::BeforeRestore, BackupKind::BeforeDrop];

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

/// A backup file name: `<db>-<date>-<time>[-<n>]<kind>.sql`, with characters Windows refuses
/// replaced. Pure.
pub fn backup_name(db: &str, date: &str, time: &str, kind: BackupKind) -> String {
    let safe: String = db.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '$') { c } else { '_' }).collect();
    format!("{safe}-{date}-{time}{}.sql", kind.suffix())
}

/// The parts of a [`backup_name`]: (database as written in the name, `YYYY-MM-DD`, `HHMMSS`,
/// kind). None for files Kiln did not name. Pure.
pub fn parse_backup_name(file: &str) -> Option<(String, String, String, BackupKind)> {
    let stem = file.strip_suffix(".sql")?;
    let (stem, kind) = BackupKind::ALL[1..]
        .iter()
        .find_map(|k| stem.strip_suffix(k.suffix()).map(|s| (s, *k)))
        .unwrap_or((stem, BackupKind::Manual));
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    // a `-<n>` added when two backups landed in the same second
    let stem = match stem.rsplit_once('-') {
        Some((head, n)) if (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()) && head.rsplit_once('-').is_some_and(|(_, t)| digits(t, 6)) => head,
        _ => stem,
    };
    let mut parts = stem.rsplitn(5, '-');
    let (time, day, month, year, db) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if !(digits(time, 6) && digits(day, 2) && digits(month, 2) && digits(year, 4)) || db.is_empty() {
        return None;
    }
    Some((db.to_string(), format!("{year}-{month}-{day}"), time.to_string(), kind))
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

fn read_head(path: &Path) -> String {
    use std::io::Read;
    let mut buf = vec![0u8; 16 * 1024];
    let n = std::fs::File::open(path).and_then(|mut f| f.read(&mut buf)).unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// Every backup in `backups\db`, newest first.
pub fn list_backups(state: &AppState) -> Vec<DbBackupFile> {
    let dir = backups_dir(state);
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut out: Vec<DbBackupFile> = rd
        .flatten()
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let (name_db, date, time, kind) = parse_backup_name(&file)?;
            let meta = e.metadata().ok().filter(|m| m.is_file())?;
            let path = e.path();
            Some(DbBackupFile {
                database: dump_database(&read_head(&path)).unwrap_or(name_db),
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
    if file.contains(['/', '\\', ':']) || file.starts_with('.') || parse_backup_name(file).is_none() {
        return Err(CmdError::invalid(format!("{file} is not a Kiln database backup")));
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

/// mysqldump of one database (schema, data, routines, events, triggers) into `backups\db`.
/// A restore is `mysql < file`: the dump creates the database itself.
pub fn backup(state: &AppState, name: &str) -> CmdResult<DbBackup> {
    let conn = connect(state)?;
    if !existing(&conn)?.iter().any(|d| d == name) {
        return Err(CmdError::not_found(format!("no database named {name}")));
    }
    backup_with(state, &conn, name, BackupKind::Manual, &AtomicBool::new(false), DUMP_TIMEOUT)
}

fn backup_with(state: &AppState, conn: &Conn, name: &str, kind: BackupKind, cancel: &AtomicBool, timeout: Duration) -> CmdResult<DbBackup> {
    let exe = conn.dump_exe().ok_or_else(|| CmdError::not_found(format!("no mysqldump.exe next to {}", win_path(&conn.client))))?;
    let dir = backups_dir(state);
    std::fs::create_dir_all(&dir)?;
    let (date, time) = crate::actions::run::local_now();
    let mut path = dir.join(backup_name(name, &date, &time, kind));
    let mut n = 2;
    while path.exists() {
        path = dir.join(backup_name(name, &date, &format!("{time}-{n}"), kind));
        n += 1;
    }
    let part = path.with_extension("sql.part");
    let mut c = Command::new(&exe);
    c.args(["-h", "127.0.0.1", "-P", &conn.port.to_string(), "-u", &conn.login.0]);
    // no date in the file, so an unchanged database dumps to the same bytes
    c.args(["--single-transaction", "--routines", "--events", "--triggers", "--skip-dump-date", "--default-character-set=utf8mb4"]);
    c.arg(format!("--result-file={}", part.to_string_lossy()));
    c.args(["--databases", name]);
    if conn.login.1.is_empty() {
        c.env_remove("MYSQL_PWD");
    } else {
        c.env("MYSQL_PWD", &conn.login.1);
    }
    let mut err = String::new();
    let result = crate::util::stream::run(&mut c, timeout, cancel, &mut |l| {
        err.push_str(&l);
        err.push('\n');
    });
    match result {
        Ok(o) if o.success() && part.is_file() => {
            std::fs::rename(&part, &path)?;
            let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            Ok(DbBackup { path: win_path(&path), bytes })
        }
        other => {
            let _ = std::fs::remove_file(&part);
            Err(CmdError::Io(match other {
                Err(e) => format!("cannot start mysqldump: {e}"),
                Ok(o) if o.cancelled => "the backup was stopped".into(),
                Ok(o) if o.timed_out => format!("mysqldump did not finish within {} s", timeout.as_secs()),
                Ok(_) => format!("mysqldump failed: {}", client_error(&err)),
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
    let backup = if backup_first { Some(backup_with(state, &conn, name, BackupKind::BeforeDrop, &AtomicBool::new(false), DUMP_TIMEOUT)?) } else { None };
    conn.query(&format!("DROP DATABASE {}", quote_ident(name)))?;
    Ok(backup)
}

/// Puts a database back as a backup has it. The current database is dumped first (unless
/// `backup_first` is off), then dropped, so tables made since the backup do not linger, and
/// the dump is fed to `mysql.exe`; it creates the database itself.
pub fn restore(state: &AppState, file: &str, backup_first: bool) -> CmdResult<RestoreResult> {
    let path = backup_file(state, file)?;
    let database = dump_database(&read_head(&path)).ok_or_else(|| CmdError::invalid(format!("{file} does not create a database (not a one-database dump)")))?;
    if SYSTEM_DBS.contains(&database.to_ascii_lowercase().as_str()) {
        return Err(CmdError::invalid(format!("{database} is a system database; Kiln does not restore it")));
    }
    let conn = connect(state)?;
    let exists = existing(&conn)?.iter().any(|d| d == &database);
    let backup = if exists && backup_first {
        Some(backup_with(state, &conn, &database, BackupKind::BeforeRestore, &AtomicBool::new(false), DUMP_TIMEOUT)?)
    } else {
        None
    };
    if exists {
        conn.query(&format!("DROP DATABASE {}", quote_ident(&database)))?;
    }
    let input = std::fs::File::open(&path)?;
    let mut c = Command::new(&conn.client);
    c.args(["-h", "127.0.0.1", "-P", &conn.port.to_string(), "-u", &conn.login.0, "--default-character-set=utf8mb4"]);
    if conn.login.1.is_empty() {
        c.env_remove("MYSQL_PWD");
    } else {
        c.env("MYSQL_PWD", &conn.login.1);
    }
    let kept = backup.as_ref().map(|b| format!(" The database as it was is in {}.", b.path)).unwrap_or_default();
    match capture_split_input(&mut c, Stdio::from(input), DUMP_TIMEOUT) {
        Some((true, _, _)) => Ok(RestoreResult { database, backup }),
        Some((false, _, err)) => Err(CmdError::Io(format!("the restore stopped part way: {}.{kept}", client_error(&err)))),
        None => Err(CmdError::Io(format!("the restore did not finish within {} min.{kept}", DUMP_TIMEOUT.as_secs() / 60))),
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

/// The automatic backups of `db`, newest first.
fn autos_of(list: &[DbBackupFile], db: &str) -> Vec<DbBackupFile> {
    list.iter().filter(|b| b.kind == BackupKind::Auto.as_str() && b.database == db).cloned().collect()
}

/// The automatic files beyond the newest `keep` (pure).
pub fn to_prune(autos_newest_first: &[DbBackupFile], keep: u32) -> &[DbBackupFile] {
    autos_newest_first.get(keep.max(1) as usize..).unwrap_or(&[])
}

/// Dumps every user database, keeps a new file only when the database changed since its last
/// automatic backup, and deletes automatic backups beyond the newest `keep`. A stopped MySQL
/// is not a failure: nothing can have changed.
pub fn auto_backup(state: &AppState, cancel: &AtomicBool, deadline: Instant) -> AutoReport {
    let mut r = AutoReport::default();
    let (server, conn) = probe(state);
    let Some(conn) = conn else {
        if matches!(server.state, DbServerState::Stopped) {
            r.lines.push("MySQL is stopped, so nothing changed; nothing to back up.".into());
        } else {
            r.error = Some(server.detail);
        }
        return r;
    };
    let dbs: Vec<String> = match existing(&conn) {
        Ok(d) => d.into_iter().filter(|n| !SYSTEM_DBS.contains(&n.to_ascii_lowercase().as_str())).collect(),
        Err(e) => {
            r.error = Some(e.to_string());
            return r;
        }
    };
    if dbs.is_empty() {
        r.lines.push("No user databases.".into());
        return r;
    }
    let keep = state.cfg().prefs.db_backup_keep.max(1);
    for db in dbs {
        if cancel.load(Ordering::SeqCst) {
            r.cancelled = true;
            break;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            r.error.get_or_insert_with(|| "ran out of time before every database was backed up".into());
            break;
        }
        let before = autos_of(&list_backups(state), &db);
        match backup_with(state, &conn, &db, BackupKind::Auto, cancel, left) {
            Err(e) => {
                r.lines.push(format!("{db}: {e}"));
                if cancel.load(Ordering::SeqCst) {
                    r.cancelled = true;
                    break;
                }
                r.error.get_or_insert_with(|| format!("{db}: {e}"));
            }
            Ok(b) => {
                let same = before.first().is_some_and(|last| last.bytes == b.bytes && std::fs::read(&last.path).ok() == std::fs::read(&b.path).ok());
                if same {
                    let _ = std::fs::remove_file(&b.path);
                    r.lines.push(format!("{db}: unchanged since {}", before[0].taken));
                    continue;
                }
                r.lines.push(format!("{db}: {} ({} bytes)", b.path, b.bytes));
                let now = autos_of(&list_backups(state), &db);
                for old in to_prune(&now, keep) {
                    match std::fs::remove_file(&old.path) {
                        Ok(()) => r.lines.push(format!("{db}: removed the old backup {}", old.file)),
                        Err(e) => r.lines.push(format!("{db}: cannot remove {}: {e}", old.file)),
                    }
                }
            }
        }
    }
    r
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
        assert_eq!(backup_name("my-app", "2026-11-15", "183000", BackupKind::Manual), "my-app-2026-11-15-183000.sql");
        assert_eq!(backup_name("a/b:c", "d", "t", BackupKind::Auto), "a_b_c-d-t-auto.sql");
    }

    #[test]
    fn backup_names_parse_back() {
        let p = |f: &str| parse_backup_name(f).map(|(d, day, t, k)| (d, day, t, k.as_str()));
        assert_eq!(p("my-app-2026-11-15-183000.sql"), Some(("my-app".into(), "2026-11-15".into(), "183000".into(), "manual")));
        assert_eq!(p("my-app-2026-11-15-183000-auto.sql"), Some(("my-app".into(), "2026-11-15".into(), "183000".into(), "auto")));
        assert_eq!(p("x-2026-11-15-183000-2-before-restore.sql"), Some(("x".into(), "2026-11-15".into(), "183000".into(), "beforeRestore")));
        assert_eq!(p("db-1-2026-01-02-030405-before-drop.sql").unwrap().0, "db-1");
        for kind in BackupKind::ALL {
            let name = backup_name("shop_2", "2026-02-28", "235959", kind);
            assert_eq!(parse_backup_name(&name).map(|x| x.3), Some(kind), "{name}");
        }
        assert_eq!(p("mysql-2026-11-15-183000.sql.part"), None);
        assert_eq!(p("notes.sql"), None);
        assert_eq!(p("-2026-11-15-183000.sql"), None);
    }

    #[test]
    fn dumps_name_their_database() {
        let head = "-- MariaDB dump 10.19\n--\n-- Host: 127.0.0.1    Database: my-app\n\nCREATE DATABASE /*!32312 IF NOT EXISTS*/ `my-app` /*!40100 DEFAULT CHARACTER SET utf8mb4 */;\n\nUSE `my-app`;\n";
        assert_eq!(dump_database(head).as_deref(), Some("my-app"));
        assert_eq!(dump_database("CREATE DATABASE /*!32312 IF NOT EXISTS*/ `a``b` ;").as_deref(), Some("a`b"));
        assert_eq!(dump_database("-- just tables\nCREATE TABLE `t` (id int);"), None);
    }

    #[test]
    fn only_the_oldest_automatic_backups_go() {
        let f = |n: &str| DbBackupFile { file: n.into(), path: n.into(), database: "a".into(), kind: "auto".into(), taken: n.into(), bytes: 1 };
        let list = [f("5"), f("4"), f("3"), f("2"), f("1")];
        assert_eq!(to_prune(&list, 3).iter().map(|b| b.file.as_str()).collect::<Vec<_>>(), ["2", "1"]);
        assert!(to_prune(&list, 5).is_empty());
        assert!(to_prune(&list, 9).is_empty());
        assert_eq!(to_prune(&list, 0).len(), 4, "always keeps one");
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
        // leftovers of an earlier run that failed part way
        for db in ["dbdemo_app", "kiln-live_b"] {
            let _ = drop_db(&state, db, db, false);
        }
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

        // automatic backups: a new file only when the database changed, the oldest pruned
        let autos = |state: &AppState| autos_of(&list_backups(state), "kiln-live_b");
        let never = AtomicBool::new(false);
        let deadline = || Instant::now() + Duration::from_secs(300);
        let before = autos(&state).len();
        let r = auto_backup(&state, &never, deadline());
        println!("auto: {:?}", r);
        check("auto backup ran", r.error.is_none() && autos(&state).len() == before + 1);
        let r = auto_backup(&state, &never, deadline());
        println!("auto again: {:?}", r.lines);
        check("unchanged database is not dumped again", autos(&state).len() == before + 1 && r.lines.iter().any(|l| l.starts_with("kiln-live_b: unchanged")));
        let first_auto = autos(&state)[0].clone();
        state.cfg_mut().prefs.db_backup_keep = 1;
        conn.query("INSERT INTO `kiln-live_b`.t VALUES (2, 'later'); CREATE TABLE `kiln-live_b`.extra (id INT)").unwrap();
        let r = auto_backup(&state, &never, deadline());
        println!("auto after a change: {:?}", r.lines);
        let now = autos(&state);
        check("changed database dumped, older automatic one pruned", now.len() == 1 && now[0].file != first_auto.file);
        state.cfg_mut().prefs.db_backup_keep = 5;
        let first_auto = backup(&state, "kiln-live_b").unwrap();
        // restore the hand-made dump (two rows, the extra table) after more changes
        conn.query("DELETE FROM `kiln-live_b`.t; CREATE TABLE `kiln-live_b`.newer (id INT)").unwrap();
        let file = first_auto.path.rsplit('\\').next().unwrap().to_string();
        let restored = restore(&state, &file, true);
        println!("restore: {restored:?}");
        check("restore made a before-restore backup", restored.as_ref().is_ok_and(|r| r.backup.as_ref().is_some_and(|b| b.path.ends_with("-before-restore.sql"))));
        check("restored rows", conn.query("SELECT COUNT(*) FROM `kiln-live_b`.t").unwrap_or_default().trim() == "2");
        check("tables made after the backup are gone", !conn.query("SHOW TABLES FROM `kiln-live_b`").unwrap_or_default().contains("newer"));
        check("restore refuses a path", restore(&state, "..\\kiln.json", false).is_err());
        check("drop needs the typed name", drop_db(&state, "kiln-live_b", "kiln-live", false).is_err());
        check("system database refused", drop_db(&state, "mysql", "mysql", false).is_err());
        let dropped = drop_db(&state, "kiln-live_b", "kiln-live_b", true);
        println!("drop: {dropped:?}");
        check("drop with backup", matches!(dropped, Ok(Some(_))));
        check("dropped", !existing(&conn).unwrap().iter().any(|d| d == "kiln-live_b"));
        // restore the first dump: it recreates the database itself
        let file = b.as_ref().unwrap().path.rsplit('\\').next().unwrap().to_string();
        let r = restore(&state, &file, true);
        check("restore a dropped database", r.as_ref().is_ok_and(|r| r.backup.is_none()));
        check("restored rows", conn.query("SELECT v FROM `kiln-live_b`.t").unwrap_or_default().trim() == "kept");
        for b in list_backups(&state).iter().filter(|b| b.kind == "auto" || b.database == "kiln-live_b" || b.database == "dbdemo_app") {
            delete_backup(&state, &b.file).unwrap();
        }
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
