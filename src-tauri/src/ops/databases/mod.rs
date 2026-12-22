//! The Databases page: what Pilotlight's database servers hold (MySQL/MariaDB and PostgreSQL), and
//! creating, dropping, backing up and restoring databases through the stack's own clients
//! (`mysql.exe` / `mysqldump.exe` with the login from Settings; `psql.exe` / `pg_dump.exe` as
//! `postgres`). Also the server probe the new-site wizard uses.
//!
//! Split by job: [`probe`] (what the servers hold), [`manage`] (create, drop, start), [`backup`]
//! and [`auto_backup`], and [`tools`] (Adminer, DBeaver, HeidiSQL). This file holds what they share:
//! the connection to each engine and the client helpers.

mod auto_backup;
mod backup;
mod manage;
mod probe;
#[cfg(test)]
mod tests;
mod tools;

pub use auto_backup::*;
pub use backup::*;
pub use manage::*;
pub use probe::*;
pub use tools::*;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::error::{CmdError, CmdResult};
use crate::ops::new_site::{capture_split, capture_split_input};
use crate::ops::postgres::{self, PgConn};
use crate::ops::{mysql, win_path};
use crate::types::DbEngine;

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
                let mut c = crate::util::cmd::background(&exe);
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
                let mut c = crate::util::cmd::background(&conn.client);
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
