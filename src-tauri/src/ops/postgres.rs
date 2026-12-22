//! Pilotlight's PostgreSQL server as the Databases page and the new-site wizard see it: the stack's
//! own `psql.exe` / `pg_dump.exe` next to the service's `postgres.exe`, user `postgres`. Pilotlight's
//! installer sets the server up to trust that user from this PC only (like MySQL's root with
//! no password), so there is no login to enter.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::error::{CmdError, CmdResult};
use crate::ops::lifecycle;
use crate::ops::new_site::capture_split;
use crate::state::AppState;
use crate::types::ServiceState;

pub const SERVICE: &str = "postgresql";
pub const DEFAULT_PORT: u16 = crate::install::post::PG_PORT;
pub const USER: &str = crate::install::post::PG_SUPERUSER;
/// Shown, never dropped (template0 refuses connections, so it is not listed at all).
pub const SYSTEM_DBS: &[&str] = &["postgres", "template0", "template1"];
const QUERY_TIMEOUT: Duration = Duration::from_secs(15);

/// `psql.exe` next to the configured service's `postgres.exe`, and its port.
pub fn client(state: &AppState) -> Option<(PathBuf, u16)> {
    let svc = state.resolved().into_iter().find(|s| s.name == SERVICE)?;
    let client = svc.bin.parent()?.join("psql.exe");
    client
        .is_file()
        .then(|| (client, svc.port.unwrap_or(DEFAULT_PORT)))
}

/// A temporary UTF-8 `.sql` file for psql, deleted when dropped.
struct SqlFile(PathBuf);

impl SqlFile {
    fn new(sql: &str) -> CmdResult<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("pilotlight-psql-{}-{n}.sql", std::process::id()));
        std::fs::write(&path, sql)?;
        Ok(SqlFile(path))
    }
}

impl Drop for SqlFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// How to reach the server once it answered.
#[derive(Debug, Clone)]
pub struct PgConn {
    pub client: PathBuf,
    pub port: u16,
    pub user: String,
}

/// The environment every client command gets: never ask for a password (there is no console),
/// give up connecting after 3 s, UTF-8 both ways, and none of the user's PG* settings that
/// could send it to another server.
fn client_env(c: &mut Command) {
    for v in [
        "PGHOST",
        "PGHOSTADDR",
        "PGPORT",
        "PGDATABASE",
        "PGUSER",
        "PGPASSWORD",
        "PGSERVICE",
        "PGSERVICEFILE",
        "PGOPTIONS",
        "PGPASSFILE",
    ] {
        c.env_remove(v);
    }
    c.env("PGCONNECT_TIMEOUT", "3")
        .env("PGCLIENTENCODING", "UTF8");
}

impl PgConn {
    fn tool(&self, exe: &str) -> PathBuf {
        self.client.with_file_name(exe)
    }

    /// A `psql` command on `database`: unaligned, tuples only, tab-separated, stop at the
    /// first error, no psqlrc.
    pub fn psql(&self, database: &str) -> Command {
        let mut c = crate::util::cmd::background(&self.client);
        c.args([
            "-X",
            "-w",
            "-q",
            "-A",
            "-t",
            "-F",
            "\t",
            "-v",
            "ON_ERROR_STOP=1",
            "-h",
            "127.0.0.1",
            "-p",
            &self.port.to_string(),
            "-U",
            &self.user,
            "-d",
            database,
        ]);
        client_env(&mut c);
        c
    }

    /// Runs `sql` on `database`; Ok(stdout) or the server's error. The SQL goes to psql as a
    /// UTF-8 file, not `-c`: Windows hands command-line arguments over in the ANSI code page,
    /// so `-c` would turn `ü` into a byte the server rejects as UTF-8.
    pub fn query_on(&self, database: &str, sql: &str) -> CmdResult<String> {
        let file = SqlFile::new(sql)?;
        let mut c = self.psql(database);
        c.arg("-f").arg(&file.0);
        match capture_split(&mut c, QUERY_TIMEOUT) {
            Some((true, out, _)) => Ok(out),
            Some((false, _, err)) => Err(CmdError::Io(client_error(&err))),
            None => Err(CmdError::Io(format!(
                "PostgreSQL did not answer within {} s",
                QUERY_TIMEOUT.as_secs()
            ))),
        }
    }

    pub fn query(&self, sql: &str) -> CmdResult<String> {
        self.query_on("postgres", sql)
    }

    pub fn dump_exe(&self) -> Option<PathBuf> {
        Some(self.tool("pg_dump.exe")).filter(|p| p.is_file())
    }

    /// `pg_dump --create` of one database into `file`: a plain SQL script that recreates the
    /// database and connects to it, so a restore is `psql -f` on `postgres`.
    pub fn dump_cmd(&self, database: &str, file: &Path) -> Option<Command> {
        let mut c = crate::util::cmd::background(self.dump_exe()?);
        c.args([
            "-w",
            "-h",
            "127.0.0.1",
            "-p",
            &self.port.to_string(),
            "-U",
            &self.user,
            "--create",
            "--encoding=UTF8",
        ]);
        c.arg(format!("--file={}", file.to_string_lossy()));
        c.arg(database);
        client_env(&mut c);
        Some(c)
    }

    /// `psql -f <file>` on `postgres` (a `--create` dump connects to its own database).
    pub fn load_cmd(&self, file: &Path) -> Command {
        let mut c = self.psql("postgres");
        c.arg("-f").arg(file);
        c
    }
}

/// The useful line of a psql / pg_dump failure (`ERROR:`, `FATAL:` or `psql: error:`), with
/// the doubled spaces PostgreSQL puts after the level collapsed. Pure.
pub fn client_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let pick = lines
        .iter()
        .find(|l| l.contains("FATAL:") || l.contains("ERROR:"))
        .or_else(|| lines.iter().find(|l| l.contains(": error:")))
        .or_else(|| {
            lines
                .iter()
                .find(|l| !l.starts_with("NOTICE:") && !l.starts_with("WARNING:"))
        });
    pick.map_or_else(
        || "psql.exe failed without a message".to_string(),
        |l| l.split_whitespace().collect::<Vec<_>>().join(" "),
    )
}

/// Why a connection failed, roughly: the login was refused (true) or nothing answered. Pure.
pub fn login_refused(stderr: &str) -> bool {
    [
        "password authentication failed",
        "no password supplied",
        "no pg_hba.conf entry",
        "role \"",
    ]
    .iter()
    .any(|s| stderr.contains(s))
}

/// "PostgreSQL 18.7" from `SELECT version()` ("PostgreSQL 18.7, compiled by ..."). Pure.
pub fn product(version: &str) -> String {
    let v = version.trim();
    let mut words = v.split_whitespace();
    match (words.next(), words.next()) {
        (Some("PostgreSQL"), Some(num)) => format!("PostgreSQL {}", num.trim_end_matches(',')),
        _ => format!("PostgreSQL {}", v.split(',').next().unwrap_or(v)),
    }
}

/// A double-quoted identifier. Pure.
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Parses `name<TAB>bytes` rows. Pure.
pub fn parse_listing(out: &str) -> Vec<(String, u64)> {
    out.lines()
        .filter_map(|l| {
            let (name, bytes) = l.rsplit_once('\t')?;
            Some((name.to_string(), bytes.trim().parse().ok()?))
        })
        .filter(|(n, _)| !n.is_empty())
        .collect()
}

pub const LISTING: &str =
    "SELECT datname, pg_database_size(oid) FROM pg_database WHERE datallowconn ORDER BY datname";
pub const TABLE_COUNT: &str = "SELECT count(*) FROM pg_catalog.pg_tables WHERE schemaname NOT IN ('pg_catalog', 'information_schema')";
pub const EXISTING: &str = "SELECT datname FROM pg_database";

/// The database a `pg_dump --create` file creates, from its first lines. Pure.
pub fn dump_database(head: &str) -> Option<String> {
    let line = head.lines().find(|l| l.starts_with("CREATE DATABASE "))?;
    let rest = &line["CREATE DATABASE ".len()..];
    if let Some(q) = rest.strip_prefix('"') {
        let mut name = String::new();
        let mut chars = q.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    name.push('"');
                    continue;
                }
                return (!name.is_empty()).then_some(name);
            }
            name.push(c);
        }
        return None;
    }
    let name: String = rest
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != ';')
        .collect();
    (!name.is_empty()).then_some(name)
}

/// Whether two dumps hold the same data. pg_dump 17.6+ starts and ends each file with a
/// `\restrict <random key>` pair, so those lines are not compared; everything else must
/// match. Pure.
pub fn same_dump(a: &str, b: &str) -> bool {
    let body = |s: &str| -> Vec<String> {
        s.lines()
            .filter(|l| !l.starts_with("\\restrict ") && !l.starts_with("\\unrestrict "))
            .map(str::to_string)
            .collect()
    };
    body(a) == body(b)
}

/// PostgreSQL has its port open but is not taking queries yet (recovering after an unclean
/// stop, or still starting). Pure.
pub fn starting_up(stderr: &str) -> bool {
    stderr.contains("the database system is starting up")
        || stderr.contains("not yet accepting connections")
        || stderr.contains("in recovery mode")
}

/// Starts Pilotlight's PostgreSQL service and waits until it takes queries: its port opens before
/// that, and after an unclean stop recovery can take a while longer.
pub fn start_server(state: &AppState) -> CmdResult<()> {
    let svc = state.service(SERVICE)?;
    lifecycle::start(state, SERVICE)?;
    let timeout = Duration::from_millis(svc.start_timeout_ms.max(10_000) + 5_000);
    let started = Instant::now();
    loop {
        let s = state.supervisor.status(SERVICE);
        match s.state {
            ServiceState::Running => break,
            ServiceState::Starting if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(200))
            }
            ServiceState::Starting => {
                return Err(CmdError::Io(
                    "PostgreSQL did not start in time; its console log (Logs page) says why".into(),
                ))
            }
            _ => {
                let why = s.last_error.unwrap_or_else(|| "it exited".into());
                return Err(CmdError::Io(format!(
                    "PostgreSQL did not start ({why}); its console log (Logs page) says why"
                )));
            }
        }
    }
    let Some((client, port)) = client(state) else {
        return Ok(());
    };
    let conn = PgConn {
        client,
        port,
        user: USER.into(),
    };
    loop {
        let mut c = conn.psql("postgres");
        c.args(["-c", "SELECT 1"]);
        match capture_split(&mut c, Duration::from_secs(8)) {
            Some((false, _, err)) if starting_up(&err) && started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(250))
            }
            Some((false, _, err)) if starting_up(&err) => {
                return Err(CmdError::Io(
                    "PostgreSQL is running but still recovering; try again in a moment".into(),
                ))
            }
            // answered, or failed for a reason waiting will not fix: the caller's probe says which
            _ => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_keep_the_server_message() {
        let refused = "psql: error: connection to server at \"127.0.0.1\", port 5432 failed: Connection refused (0x0000274D/10061)\n\tIs the server running on that host and accepting TCP/IP connections?\n";
        assert!(client_error(refused).starts_with("psql: error: connection to server at \"127.0.0.1\", port 5432 failed: Connection refused"));
        assert!(!login_refused(refused));
        assert_eq!(
            client_error("ERROR:  database \"a\" already exists\n"),
            "ERROR: database \"a\" already exists"
        );
        let pw = "psql: error: connection to server at \"127.0.0.1\", port 5432 failed: FATAL:  password authentication failed for user \"postgres\"\n";
        assert!(client_error(pw).contains("FATAL: password authentication failed"));
        assert!(login_refused(pw));
        let recovering = "psql: error: connection to server at \"127.0.0.1\", port 5432 failed: FATAL:  the database system is starting up
";
        assert!(starting_up(recovering) && !login_refused(recovering));
        assert!(!starting_up(pw));
        assert_eq!(
            client_error("NOTICE:  x\npg_dump: error: query failed"),
            "pg_dump: error: query failed"
        );
        assert_eq!(client_error(""), "psql.exe failed without a message");
    }

    #[test]
    fn versions_listings_and_names() {
        assert_eq!(
            product("PostgreSQL 18.7, compiled by Visual C++ build 1944, 64-bit\n"),
            "PostgreSQL 18.7"
        );
        assert_eq!(product(" PostgreSQL 19.0 on x86_64"), "PostgreSQL 19.0");
        assert_eq!(
            parse_listing("my-app\t7859715\npostgres\t7614979\n\n"),
            vec![("my-app".into(), 7_859_715), ("postgres".into(), 7_614_979)]
        );
        assert_eq!(quote_ident("my-app"), "\"my-app\"");
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn dumps_name_their_database() {
        let head = "\\restrict abc\n--\n-- PostgreSQL database dump\n--\nSET statement_timeout = 0;\n\nCREATE DATABASE shop WITH TEMPLATE = template0 ENCODING = 'UTF8' LOCALE_PROVIDER = builtin LOCALE = 'C' BUILTIN_LOCALE = 'C.UTF-8';\n\\connect shop\n";
        assert_eq!(dump_database(head).as_deref(), Some("shop"));
        assert_eq!(
            dump_database("CREATE DATABASE \"my-app\" WITH TEMPLATE = template0;").as_deref(),
            Some("my-app")
        );
        assert_eq!(
            dump_database("CREATE DATABASE \"a\"\"b\" WITH x;").as_deref(),
            Some("a\"b")
        );
        assert_eq!(dump_database("CREATE DATABASE x;").as_deref(), Some("x"));
        assert_eq!(dump_database("-- no database\nCREATE TABLE t ();"), None);
    }

    /// Live: a scratch stack made by `install::tests::live_serve` (its `home` and `stack`).
    /// Installs PostgreSQL into it if missing (`PILOTLIGHT_LIVE_PG=19.0` picks a version: 19.0's zip
    /// is 70 MB, the others about 390 MB), starts it on 5432, runs what the Databases page does,
    /// then stops it and checks the server logged a clean shutdown. Starts nothing else; no
    /// hosts, no sites apply.
    /// `PILOTLIGHT_LIVE_SERVE=<that folder> cargo test live_postgres -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_postgres() {
        use crate::config::AppPaths;
        use crate::ops::databases::{self as db, BackupKind};
        use crate::types::{DbEngine, DbServerState, Tool};
        use std::sync::atomic::AtomicBool;
        const PG: DbEngine = DbEngine::Postgresql;

        let base = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
        let paths = AppPaths::from_home(base.join("home"), false);
        crate::seed::seed_defaults(&paths).unwrap();
        let cfg = crate::config::load(&paths).unwrap();
        let state = AppState::new(paths, cfg);
        let root = state.root();
        if crate::install::detect::version_folders(
            &root.join("bin").join("postgresql"),
            "bin\\postgres.exe",
        )
        .is_empty()
        {
            let r = crate::install::install(
                &state,
                Tool::Postgresql,
                std::env::var("PILOTLIGHT_LIVE_PG").ok(),
                &|p| {
                    if let Some(l) = p.line {
                        println!("  [{}] {l}", p.phase);
                    }
                },
            )
            .unwrap_or_else(|e| panic!("install: {e}"));
            println!(
                "installed {}: notes {:?} warnings {:?}",
                r.version, r.notes, r.warnings
            );
            assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        }
        let entry = state
            .entries()
            .into_iter()
            .find(|e| e.info.name == SERVICE)
            .unwrap();
        assert!(entry.info.enabled, "the service was turned on");
        assert_eq!(
            db::probe_pg(&state).0.state,
            DbServerState::Stopped,
            "starts stopped (nothing else on 5432)"
        );

        let mut failures = Vec::new();
        let mut check = |what: &str, ok: bool| {
            println!("{} {what}", if ok { "ok  " } else { "FAIL" });
            if !ok {
                failures.push(what.to_string());
            }
        };
        db::start_server(&state, PG).unwrap();
        for leftover in ["kl_pg", "kl_site_db"] {
            println!(
                "leftover {leftover}: {:?}",
                db::drop_db(&state, PG, leftover, leftover, false)
            );
        }
        let s = db::status(&state, PG);
        println!("server: {:?}", s.server);
        check(
            "answers as postgres",
            s.server.state == DbServerState::Ok && !s.server.external && s.server.can_dump,
        );
        check(
            "engines list both",
            s.engines.contains(&DbEngine::Postgresql),
        );
        check(
            "postgres is a system database",
            s.databases.iter().any(|d| d.name == "postgres" && d.system),
        );

        check("create", db::create(&state, PG, "kl_pg").is_ok());
        check(
            "create duplicate refused",
            db::create(&state, PG, "kl_pg").is_err(),
        );
        check(
            "system name refused",
            db::create(&state, PG, "template1").is_err(),
        );
        let conn = PgConn {
            client: client(&state).unwrap().0,
            port: DEFAULT_PORT,
            user: USER.into(),
        };
        conn.query_on(
            "kl_pg",
            "CREATE TABLE t (id int PRIMARY KEY, v text); INSERT INTO t VALUES (1, 'kept ünïcode')",
        )
        .unwrap();
        let s = db::status(&state, PG);
        check(
            "table counted",
            s.databases
                .iter()
                .any(|d| d.name == "kl_pg" && d.tables == 1 && d.bytes > 0),
        );

        // a Laravel-shaped site on pgsql whose database is missing
        let site = root.join("www").join("kl-pg");
        std::fs::create_dir_all(&site).unwrap();
        std::fs::write(site.join(".env"), "DB_CONNECTION=pgsql\nDB_HOST=127.0.0.1\nDB_PORT=5432\nDB_DATABASE=kl_site_db\nDB_USERNAME=postgres\n").unwrap();
        let s = db::status(&state, PG);
        check(
            "site listed as missing its database",
            s.sites
                .iter()
                .any(|x| x.site == "kl-pg" && !x.exists && x.problem.is_none()),
        );
        check(
            "not listed on the MySQL side",
            !db::status(&state, DbEngine::Mysql)
                .sites
                .iter()
                .any(|x| x.site == "kl-pg"),
        );
        check(
            "create for site",
            db::create_for_site(&state, "kl-pg").ok().as_deref() == Some("kl_site_db"),
        );
        check(
            "database shows its site",
            db::status(&state, PG)
                .databases
                .iter()
                .any(|d| d.name == "kl_site_db" && d.sites == ["kl-pg.test"]),
        );

        let b = db::backup(&state, PG, "kl_pg").unwrap();
        println!("backup: {b:?}");
        let dump = std::fs::read_to_string(&b.path).unwrap_or_default();
        check(
            "backup is a .pg.sql that recreates the database",
            b.path.ends_with(".pg.sql")
                && dump.contains("CREATE DATABASE kl_pg")
                && dump.contains("kept ünïcode"),
        );
        check(
            "listed as PostgreSQL's",
            db::status(&state, PG)
                .backups
                .iter()
                .any(|f| f.path == b.path && f.database == "kl_pg"),
        );
        check(
            "not on the MySQL side",
            !db::status(&state, DbEngine::Mysql)
                .backups
                .iter()
                .any(|f| f.path == b.path),
        );

        // automatic backups: unchanged twice (pg_dump's random \restrict keys aside) -> one file
        let autos = || {
            db::list_backups(&state)
                .into_iter()
                .filter(|f| {
                    f.engine == PG && f.database == "kl_pg" && f.kind == BackupKind::Auto.as_str()
                })
                .count()
        };
        let never = AtomicBool::new(false);
        let before = autos();
        let r = db::auto_backup(&state, &never, Instant::now() + Duration::from_secs(300));
        println!("auto: {:?}", r.lines);
        check(
            "auto backup ran",
            r.error.is_none() && autos() == before + 1,
        );
        let r = db::auto_backup(&state, &never, Instant::now() + Duration::from_secs(300));
        println!("auto again: {:?}", r.lines);
        check(
            "unchanged database is not dumped again",
            autos() == before + 1 && r.lines.iter().any(|l| l.contains("kl_pg: unchanged")),
        );

        // restore the hand-made backup over later changes, with a connection held open
        conn.query_on("kl_pg", "DELETE FROM t; CREATE TABLE newer (id int)")
            .unwrap();
        let file = b.path.rsplit('\\').next().unwrap().to_string();
        let restored = db::restore(&state, &file, true);
        println!("restore: {restored:?}");
        check(
            "restore made a before-restore backup",
            restored.as_ref().is_ok_and(|r| {
                r.backup
                    .as_ref()
                    .is_some_and(|b| b.path.ends_with("-before-restore.pg.sql"))
            }),
        );
        check(
            "restored rows",
            conn.query_on("kl_pg", "SELECT v FROM t")
                .unwrap_or_default()
                .trim()
                == "kept ünïcode",
        );
        check(
            "tables made after the backup are gone",
            conn.query_on(
                "kl_pg",
                "SELECT count(*) FROM pg_tables WHERE tablename = 'newer'",
            )
            .unwrap_or_default()
            .trim()
                == "0",
        );
        check(
            "drop needs the typed name",
            db::drop_db(&state, PG, "kl_pg", "kl", false).is_err(),
        );
        check(
            "system database refused",
            db::drop_db(&state, PG, "postgres", "postgres", false).is_err(),
        );
        check(
            "drop with backup",
            matches!(db::drop_db(&state, PG, "kl_pg", "kl_pg", true), Ok(Some(_))),
        );
        check(
            "restore a dropped database",
            db::restore(&state, &file, true).is_ok_and(|r| r.backup.is_none()),
        );
        check(
            "restored again",
            conn.query_on("kl_pg", "SELECT count(*) FROM t")
                .unwrap_or_default()
                .trim()
                == "1",
        );

        // killed with writes in flight (as when Pilotlight or the PC dies): the next start recovers
        // first, and start_server must not return before queries work
        conn.query_on(
            "kl_pg",
            "INSERT INTO t SELECT g, 'bulk' FROM generate_series(2, 20000) g",
        )
        .unwrap();
        state.supervisor.terminate_unchecked(SERVICE);
        check("start after a kill", db::start_server(&state, PG).is_ok());
        check(
            "create works straight away",
            db::create(&state, PG, "kl_after_crash").is_ok(),
        );
        check(
            "committed rows survived",
            conn.query_on("kl_pg", "SELECT count(*) FROM t")
                .unwrap_or_default()
                .trim()
                == "20000",
        );
        check(
            "drop works",
            db::drop_db(&state, PG, "kl_after_crash", "kl_after_crash", false).is_ok(),
        );

        for f in db::list_backups(&state)
            .iter()
            .filter(|f| f.engine == PG && (f.database == "kl_pg" || f.database == "kl_site_db"))
        {
            db::delete_backup(&state, &f.file).unwrap();
        }
        check(
            "clean up",
            db::drop_db(&state, PG, "kl_pg", "kl_pg", false).is_ok()
                && db::drop_db(&state, PG, "kl_site_db", "kl_site_db", false).is_ok(),
        );
        std::fs::remove_dir_all(&site).unwrap();

        lifecycle::stop(&state, SERVICE).unwrap();
        let log = std::fs::read_to_string(state.paths.logs.join("postgresql.console.log"))
            .unwrap_or_default();
        let tail: Vec<&str> = log.lines().rev().take(6).collect();
        println!("console log, last lines: {tail:?}");
        check(
            "fast shutdown, not killed",
            tail.iter()
                .any(|l| l.contains("database system is shut down")),
        );
        check(
            "stopped again",
            db::probe_pg(&state).0.state == DbServerState::Stopped,
        );
        assert!(failures.is_empty(), "failed: {failures:?}");
    }

    #[test]
    fn restrict_keys_do_not_make_dumps_differ() {
        let a = "\\restrict AAA\nCREATE TABLE t (id int);\nCOPY t (id) FROM stdin;\n1\n\\.\n\\unrestrict AAA\n";
        let b = a.replace("AAA", "BBB");
        assert!(same_dump(a, &b));
        assert!(!same_dump(a, &b.replace("1\n\\.", "2\n\\.")));
    }
}
