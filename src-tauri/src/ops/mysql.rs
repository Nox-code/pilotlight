//! The MySQL login Pilotlight uses (Settings), and resetting the root password without knowing the
//! old one: MySQL is started once with `--init-file`, whose `ALTER USER` runs with full
//! privileges before any client connects.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::error::{CmdError, CmdResult};
use crate::ops::lifecycle;
use crate::ops::new_site::capture;
use crate::state::AppState;
use crate::types::ServiceState;

pub const SERVICE: &str = "mysql";
/// The users the reset changes (whichever exist).
const ROOT_HOSTS: &[&str] = &["localhost", "127.0.0.1", "::1"];

/// The MySQL client and port of the configured MySQL service.
pub fn client(state: &AppState) -> Option<(PathBuf, u16)> {
    let svc = state.resolved().into_iter().find(|s| s.name == SERVICE)?;
    let client = svc.bin.parent()?.join("mysql.exe");
    client.is_file().then(|| (client, svc.port.unwrap_or(3306)))
}

/// The MySQL login from Settings: (user, password).
pub fn login(state: &AppState) -> (String, String) {
    let p = &state.cfg().prefs;
    let user = if p.mysql_user.trim().is_empty() {
        "root".to_string()
    } else {
        p.mysql_user.trim().to_string()
    };
    (user, p.mysql_password.clone())
}

/// A `mysql.exe -e <sql>` command. The password goes in MYSQL_PWD, not on the command line.
pub fn cmd(client: &Path, port: u16, (user, password): &(String, String), sql: &str) -> Command {
    let mut c = crate::util::cmd::background(client);
    c.args([
        "-h",
        "127.0.0.1",
        "-P",
        &port.to_string(),
        "-u",
        user,
        "--connect-timeout=3",
        "-e",
        sql,
    ]);
    if password.is_empty() {
        c.env_remove("MYSQL_PWD");
    } else {
        c.env("MYSQL_PWD", password);
    }
    c
}

/// A single-quoted SQL string literal (default sql_mode, where backslash escapes). Pure.
pub fn sql_string(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The init file: one `ALTER USER IF EXISTS` per root host, one statement per line. Pure.
pub fn reset_sql(password: &str) -> String {
    let pw = sql_string(password);
    ROOT_HOSTS
        .iter()
        .map(|h| format!("ALTER USER IF EXISTS 'root'@'{h}' IDENTIFIED BY {pw};\n"))
        .collect()
}

/// Deletes the init file (it holds the password) however the reset ends.
struct TempFile(PathBuf);
impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Sets the root password to `password` (empty = none) and saves root + it as the MySQL login.
/// MySQL is stopped, started once with the init file, checked, then restarted normally; if it
/// was not running before, it is left stopped. The caller holds the operation lock.
pub fn reset_root_password(state: &AppState, password: &str) -> CmdResult<()> {
    if password.chars().any(char::is_control) {
        return Err(CmdError::invalid(
            "the password cannot contain line breaks or control characters",
        ));
    }
    let svc = state.service(SERVICE)?;
    let (client, port) = client(state).ok_or_else(|| {
        CmdError::not_found("no MySQL service with a mysql.exe client is configured")
    })?;

    // stop it, including a copy left running outside Pilotlight
    let mut was_running = !matches!(
        state.supervisor.status(SERVICE).state,
        ServiceState::Stopped | ServiceState::Crashed
    );
    lifecycle::stop(state, SERVICE)?;
    if let Some((root, pids)) = lifecycle::find_unmanaged(&svc) {
        was_running = true;
        state.supervisor.adopt(&svc, root, &pids)?;
        lifecycle::stop(state, SERVICE)?;
    }

    let file = TempFile(state.paths.home.join("mysql-reset.sql"));
    std::fs::write(&file.0, reset_sql(password))?;
    let arg = format!(
        "--init-file={}",
        file.0.to_string_lossy().replace('\\', "/")
    );
    lifecycle::start_with_args(state, SERVICE, &[arg])?;

    let ready = wait_running(
        state,
        Duration::from_millis(svc.start_timeout_ms.max(10_000) + 5_000),
    );
    let checked = ready.and_then(|()| {
        let login = ("root".to_string(), password.to_string());
        match capture(&mut cmd(&client, port, &login, "SELECT 1"), Duration::from_secs(8)) {
            Some((true, _)) => Ok(()),
            Some((false, out)) if out.contains("Access denied") => Err(CmdError::Io(
                "MySQL started but did not accept the new password; the MySQL error log (Logs page) says why".into(),
            )),
            _ => Err(CmdError::Io(format!("MySQL is not answering on port {port}; see the MySQL error log"))),
        }
    });
    drop(file);
    // never leave it running with --init-file on its command line
    let _ = lifecycle::stop(state, SERVICE);
    checked?;

    {
        let mut cfg = state.cfg_mut();
        let previous = cfg.prefs.clone();
        cfg.prefs.mysql_user = "root".into();
        cfg.prefs.mysql_password = password.to_string();
        if let Err(e) = crate::config::save(&state.paths, &cfg) {
            cfg.prefs = previous;
            return Err(CmdError::Io(format!(
                "the password was changed but pilotlight.json could not be saved: {e}"
            )));
        }
    }
    if was_running {
        lifecycle::start(state, SERVICE)?;
    }
    Ok(())
}

pub(crate) fn wait_running(state: &AppState, timeout: Duration) -> CmdResult<()> {
    let started = Instant::now();
    loop {
        let s = state.supervisor.status(SERVICE);
        match s.state {
            ServiceState::Running => return Ok(()),
            ServiceState::Starting if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(200))
            }
            ServiceState::Starting => {
                return Err(CmdError::Io(
                    "MySQL did not start in time; see the MySQL error log".into(),
                ))
            }
            _ => {
                let why = s.last_error.unwrap_or_else(|| "it exited".into());
                return Err(CmdError::Io(format!(
                    "MySQL did not start with the reset file ({why}); see the MySQL error log"
                )));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_are_escaped_in_sql() {
        assert_eq!(sql_string(""), "''");
        assert_eq!(sql_string(r"it's a\b"), r"'it\'s a\\b'");
    }

    /// Live: changes the REAL root password of the Laragon MySQL. Scratch home with `services\`
    /// copied in. `PILOTLIGHT_LIVE_HOME=... PILOTLIGHT_LIVE_PW=... cargo test live_mysql_reset -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_mysql_reset() {
        use crate::config::{AppPaths, PilotlightJson};
        let home = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_HOME").unwrap());
        let pw = std::env::var("PILOTLIGHT_LIVE_PW").unwrap_or_default();
        let paths = AppPaths::from_home(home, false);
        let mut cfg = PilotlightJson {
            root: "C:\\laragon".into(),
            ..Default::default()
        };
        cfg.versions
            .insert("mysql".into(), "mysql-8.3.0-winx64".into());
        let state = AppState::new(paths, cfg);
        let t = Instant::now();
        let r = reset_root_password(&state, &pw);
        println!(
            "reset: {r:?} in {:?}; status now {:?}",
            t.elapsed(),
            state.supervisor.status(SERVICE).state
        );
        println!("saved login: {:?}", login(&state));
        r.unwrap();
    }

    #[test]
    fn reset_sql_covers_each_root_host() {
        let sql = reset_sql("pw");
        assert_eq!(sql.lines().count(), 3);
        assert!(sql.starts_with("ALTER USER IF EXISTS 'root'@'localhost' IDENTIFIED BY 'pw';\n"));
        assert!(sql.contains("'root'@'::1'"));
    }
}
