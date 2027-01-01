//! The Config page: the main config file of each service (httpd.conf, nginx.conf, my.ini,
//! php.ini, postgresql.conf, ...) to read and save, and Apache's `LoadModule` lines to turn on
//! and off. Every save goes the same way: back up, write, run the server's own syntax check
//! when it has one, restart the service if Pilotlight runs it, and put the old file back (and the
//! service up again) when the check or the restart fails.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::error::{CmdError, CmdResult};
use crate::ops::{lifecycle, sites};
use crate::services::manifest::ResolvedService;
use crate::state::AppState;
use crate::types::{
    ApacheModule, ApacheModules, ConfigFile, ConfigSaveReport, ConfigText, ServiceState,
};
use crate::util::fs::{backup_file, write_atomic};

const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
/// Extra time on top of the manifest's start timeout before a restart counts as failed.
const RESTART_SLACK: Duration = Duration::from_secs(5);

// ---- pure ---------------------------------------------------------------------------------

/// Gives `new` the line endings of `old` (a textarea hands back `\n` only).
pub fn match_line_endings(old: &str, new: &str) -> String {
    let lf = new.replace("\r\n", "\n");
    if old.contains("\r\n") {
        lf.replace('\n', "\r\n")
    } else {
        lf
    }
}

/// `(name, file, enabled)` of a `LoadModule` line, commented out or not.
fn module_line(line: &str) -> Option<(String, String, bool)> {
    let t = line.trim_start();
    let enabled = !t.starts_with('#');
    let t = t.trim_start_matches('#').trim_start();
    let rest = t
        .get(..10)
        .filter(|k| k.eq_ignore_ascii_case("LoadModule"))
        .map(|_| &t[10..])?;
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let mut parts = rest.split_whitespace();
    let name = parts.next()?.to_string();
    let file = parts.next()?.trim_matches(['"', '\'']).to_string();
    // a commented line must still look like a directive, not prose that mentions one
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        || parts.next().is_some_and(|w| !w.starts_with('#'))
    {
        return None;
    }
    Some((name, file, enabled))
}

/// Every module httpd.conf mentions, in file order; a module listed twice is enabled when
/// any of its lines is.
pub fn parse_modules(conf: &str) -> Vec<(String, String, bool)> {
    let mut out: Vec<(String, String, bool)> = Vec::new();
    for (name, file, enabled) in conf.lines().filter_map(module_line) {
        match out.iter_mut().find(|m| m.0 == name) {
            Some(m) => {
                if enabled && !m.2 {
                    *m = (name, file, true);
                }
            }
            None => out.push((name, file, enabled)),
        }
    }
    out
}

/// Turns a module on (uncomments its first line, unless one is already on) or off (comments
/// out every line that loads it). `None` when httpd.conf has no line for it.
pub fn set_module(conf: &str, name: &str, on: bool) -> Option<String> {
    let lines: Vec<&str> = conf.split_inclusive('\n').collect();
    let hits: Vec<(usize, bool)> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| module_line(l).filter(|m| m.0 == name).map(|m| (i, m.2)))
        .collect();
    if hits.is_empty() {
        return None;
    }
    let mut out: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    if on {
        if hits.iter().any(|h| h.1) {
            return Some(conf.to_string());
        }
        let i = hits[0].0;
        let indent: String = out[i]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        out[i] = format!(
            "{indent}{}",
            out[i].trim_start().trim_start_matches('#').trim_start()
        );
    } else {
        for (i, _) in hits.into_iter().filter(|h| h.1) {
            let indent: String = out[i]
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            out[i] = format!("{indent}#{}", out[i].trim_start());
        }
    }
    Some(out.concat())
}

/// `ServerRoot` from httpd.conf, when it is a plain path.
fn server_root(conf: &str) -> Option<String> {
    conf.lines().map(str::trim).find_map(|l| {
        let rest = l
            .get(..10)
            .filter(|k| k.eq_ignore_ascii_case("ServerRoot"))
            .map(|_| l[10..].trim())?;
        let v = rest.trim_matches(['"', '\'']).to_string();
        (!v.is_empty() && !v.contains("${")).then_some(v)
    })
}

/// php.ini problems PHP only reports as output (its exit code stays 0).
pub fn php_check_failed(output: &str) -> bool {
    let o = output.to_ascii_lowercase();
    o.contains("syntax error") || o.contains("parse error")
}

// ---- which files ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Check {
    None,
    Apache,
    Nginx,
    Mysql,
    Php,
}

impl Check {
    fn label(self) -> Option<String> {
        match self {
            Check::None => None,
            Check::Apache => Some("httpd -t".into()),
            Check::Nginx => Some("nginx -t".into()),
            Check::Mysql => Some("mysqld --validate-config".into()),
            Check::Php => Some("php -c php.ini".into()),
        }
    }
}

struct Target {
    file: ConfigFile,
    path: PathBuf,
    check: Check,
    svc: ResolvedService,
    /// The program the check runs (php.exe for php.ini, else the service's own).
    exe: PathBuf,
}

/// `--defaults-file=<path>` from a service's args.
fn defaults_file(args: &[String]) -> Option<PathBuf> {
    args.iter()
        .find_map(|a| a.strip_prefix("--defaults-file="))
        .map(PathBuf::from)
}

fn targets(state: &AppState) -> Vec<Target> {
    let mut out = Vec::new();
    let running = |n: &str| state.supervisor.status(n).state == ServiceState::Running;
    let mk = |svc: &ResolvedService, id: &str, path: PathBuf, check: Check, exe: PathBuf| {
        let label = path
            .file_name()
            .map_or_else(|| id.to_string(), |f| f.to_string_lossy().into_owned());
        Target {
            file: ConfigFile {
                id: id.to_string(),
                label,
                service: svc.name.clone(),
                service_label: svc.label.clone(),
                path: crate::ops::win_path(&path),
                exists: path.is_file(),
                check: check.label(),
                running: running(&svc.name),
                modules: check == Check::Apache,
            },
            path,
            check,
            svc: svc.clone(),
            exe,
        }
    };
    let resolved = state.resolved();
    for svc in &resolved {
        let path = match (&svc.main_config, svc.name.as_str()) {
            (Some(p), _) => p.clone(),
            (None, "mysql") => match defaults_file(&svc.args) {
                Some(p) => p,
                None => continue,
            },
            _ => continue,
        };
        let check = match svc.name.as_str() {
            "apache" => Check::Apache,
            "nginx" => Check::Nginx,
            // MariaDB has no --validate-config: its restart is the check
            "mysql"
                if !svc
                    .version
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .contains("mariadb") =>
            {
                Check::Mysql
            }
            _ => Check::None,
        };
        out.push(mk(svc, &svc.name, path, check, svc.bin.clone()));
    }
    // php.ini of the stack's PHP, restarted through whatever runs PHP for the sites
    let runner = if sites::web_server(state) == "nginx" {
        crate::services::php_pool::SERVICE
    } else {
        "apache"
    };
    let php_dir = state
        .cfg()
        .versions
        .get("php")
        .map(|f| crate::php::discover::php_root(&state.root()).join(f))
        .filter(|d| d.is_dir());
    if let (Some(dir), Some(svc)) = (php_dir, resolved.iter().find(|s| s.name == runner)) {
        let mut t = mk(
            svc,
            "php",
            crate::php::ini::ini_path(&dir),
            Check::Php,
            dir.join("php.exe"),
        );
        t.file.label = format!(
            "php.ini ({})",
            dir.file_name()
                .map_or_else(String::new, |f| f.to_string_lossy().into_owned())
        );
        out.push(t);
    }
    out
}

fn target(state: &AppState, id: &str) -> CmdResult<Target> {
    targets(state)
        .into_iter()
        .find(|t| t.file.id == id)
        .ok_or_else(|| CmdError::not_found(format!("no config file {id}")))
}

pub fn list(state: &AppState) -> Vec<ConfigFile> {
    targets(state).into_iter().map(|t| t.file).collect()
}

fn modified_ms(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn read_text(path: &Path) -> CmdResult<String> {
    let bytes = std::fs::read(path)
        .map_err(|e| CmdError::Io(format!("cannot read {}: {e}", path.display())))?;
    String::from_utf8(bytes).map_err(|_| {
        CmdError::invalid(format!(
            "{} is not UTF-8 text; edit it in another editor",
            path.display()
        ))
    })
}

pub fn read(state: &AppState, id: &str) -> CmdResult<ConfigText> {
    let t = target(state, id)?;
    let text = read_text(&t.path)?;
    Ok(ConfigText {
        modified: modified_ms(&t.path),
        file: t.file,
        text,
    })
}

// ---- checks and saving ----------------------------------------------------------------------

/// Runs the file's syntax check: `Ok(output)` when it passed (or there is none).
fn run_check(t: &Target) -> Result<Option<String>, String> {
    let path = t.path.to_string_lossy().into_owned();
    let mut cmd = crate::util::cmd::background(&t.exe);
    match t.check {
        Check::None => return Ok(None),
        Check::Apache => cmd.args(&t.svc.args).args(["-t", "-f", &path]),
        Check::Nginx => cmd.args([
            "-t",
            "-p",
            &format!(
                "{}/",
                t.svc.cwd.to_string_lossy().trim_end_matches(['/', '\\'])
            ),
            "-c",
            &path,
        ]),
        Check::Mysql => cmd.args([
            format!("--defaults-file={path}"),
            "--validate-config".into(),
        ]),
        Check::Php => cmd.args(["-c", &path, "-r", "echo 'ok';"]),
    };
    if t.svc.cwd.is_dir() {
        cmd.current_dir(&t.svc.cwd);
    }
    if !t.exe.is_file() {
        return Err(format!(
            "{} is missing, so the file could not be checked",
            t.exe.display()
        ));
    }
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut lines = Vec::new();
    let out = crate::util::stream::run(&mut cmd, CHECK_TIMEOUT, &cancel, &mut |l| lines.push(l))
        .map_err(|e| format!("cannot run the check: {e}"))?;
    let text = lines.join("\n").trim().to_string();
    let failed = !out.success() || (t.check == Check::Php && php_check_failed(&text));
    if out.timed_out {
        return Err("the check did not finish in time".into());
    }
    if failed {
        return Err(if text.is_empty() {
            format!("the check exited with code {}", out.code.unwrap_or(-1))
        } else {
            text
        });
    }
    Ok(Some(if text.is_empty() { "OK".into() } else { text }))
}

/// Waits until `name` is running (`Err(reason)` when it crashed or took too long).
fn wait_running(state: &AppState, name: &str, timeout: Duration) -> Result<(), String> {
    let start = Instant::now();
    loop {
        let s = state.supervisor.status(name);
        match s.state {
            ServiceState::Running => return Ok(()),
            ServiceState::Starting if start.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(200))
            }
            ServiceState::Starting => return Err("it did not come up in time".into()),
            _ => return Err(s.last_error.unwrap_or_else(|| "it exited".into())),
        }
    }
}

/// Writes `new` over `t.path` (backup first), checks it, restarts the service if it was
/// running. Any failure puts `old` back and the service up again. Assumes the operation lock.
fn apply(
    state: &AppState,
    t: Target,
    old: &str,
    new: String,
    reason: &str,
) -> CmdResult<ConfigSaveReport> {
    if new == old {
        return Ok(ConfigSaveReport {
            modified: modified_ms(&t.path),
            file: t.file,
            backup: None,
            check_output: None,
            restarted: false,
            changed: false,
            text: new,
        });
    }
    let old_time = std::fs::metadata(&t.path).and_then(|m| m.modified()).ok();
    let backup = backup_file(&t.path, &state.paths.backups, reason)
        .map_err(|e| CmdError::Io(format!("cannot back up {}: {e}", t.path.display())))?;
    write_atomic(&t.path, new.as_bytes())
        .map_err(|e| CmdError::Io(format!("cannot write {}: {e}", t.path.display())))?;
    // the old bytes and the old timestamp, so the editor's copy still counts as current
    let restore = || {
        write_atomic(&t.path, old.as_bytes())
            .and_then(|_| match old_time {
                Some(when) => std::fs::OpenOptions::new()
                    .write(true)
                    .open(&t.path)?
                    .set_modified(when),
                None => Ok(()),
            })
            .map_err(|e| {
                format!(
                    " Putting the old file back failed too ({e}); it is in {}.",
                    backup.display()
                )
            })
            .err()
            .unwrap_or_default()
    };

    let check_output = match run_check(&t) {
        Ok(o) => o,
        Err(why) => {
            let extra = restore();
            return Err(CmdError::invalid(format!(
                "{} found a problem, so nothing was saved or restarted.{extra}\n{why}",
                t.file.check.clone().unwrap_or_default()
            )));
        }
    };

    let mut restarted = false;
    if state.supervisor.status(&t.svc.name).state == ServiceState::Running {
        let timeout = Duration::from_millis(t.svc.start_timeout_ms) + RESTART_SLACK;
        let outcome = lifecycle::restart(state, &t.svc.name)
            .map_err(|e| e.to_string())
            .and_then(|_| wait_running(state, &t.svc.name, timeout));
        if let Err(why) = outcome {
            let extra = restore();
            let _ = lifecycle::stop(state, &t.svc.name);
            let back_up = lifecycle::start(state, &t.svc.name)
                .map_err(|e| e.to_string())
                .and_then(|_| wait_running(state, &t.svc.name, timeout));
            let again = match back_up {
                Ok(()) => format!("{} is running again with the old file.", t.svc.label),
                Err(e) => format!(
                    "{} did not start with the old file either: {e}",
                    t.svc.label
                ),
            };
            return Err(CmdError::invalid(format!(
                "{} did not start with the new file ({why}). The old file is back.{extra} {again}",
                t.svc.label
            )));
        }
        restarted = true;
    }
    let mut file = t.file.clone();
    file.running = state.supervisor.status(&t.svc.name).state == ServiceState::Running;
    Ok(ConfigSaveReport {
        modified: modified_ms(&t.path),
        file,
        backup: Some(crate::ops::win_path(&backup)),
        check_output,
        restarted,
        changed: true,
        text: new,
    })
}

/// Saves edited text. `modified` is what [`read`] returned: a file changed elsewhere since is
/// refused rather than overwritten. Assumes the operation lock.
pub fn save(state: &AppState, id: &str, text: &str, modified: u64) -> CmdResult<ConfigSaveReport> {
    let t = target(state, id)?;
    let old = read_text(&t.path)?;
    if modified_ms(&t.path) != modified {
        return Err(CmdError::invalid(format!(
            "{} changed on disk since you opened it; reload it first",
            t.file.label
        )));
    }
    let new = match_line_endings(&old, text);
    apply(state, t, &old, new, "an edit on the Config page")
}

/// Puts `text` in the config file at `path` through the same check-and-restart path as a save,
/// byte for byte. `None` when `path` is not one of the Config page's files (or is gone), so the
/// caller writes it itself. Assumes the operation lock.
pub fn replace(
    state: &AppState,
    path: &Path,
    text: &str,
    reason: &str,
) -> Option<CmdResult<ConfigSaveReport>> {
    let wanted = path.to_string_lossy();
    let t = targets(state).into_iter().find(|t| {
        t.file.exists && crate::util::paths::same_path(&t.path.to_string_lossy(), &wanted)
    })?;
    Some(read_text(&t.path).and_then(|old| apply(state, t, &old, text.to_string(), reason)))
}

// ---- Apache modules ---------------------------------------------------------------------------

pub fn apache_modules(state: &AppState) -> CmdResult<ApacheModules> {
    let t = target(state, "apache")?;
    let conf = read_text(&t.path)?;
    let base = server_root(&conf)
        .map(PathBuf::from)
        .unwrap_or_else(|| t.svc.cwd.clone());
    let modules = parse_modules(&conf)
        .into_iter()
        .map(|(name, file, enabled)| {
            let exists = (!file.contains("${")).then(|| {
                let p = Path::new(&file);
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    base.join(p)
                }
                .is_file()
            });
            ApacheModule {
                name,
                file,
                enabled,
                exists,
            }
        })
        .collect();
    Ok(ApacheModules {
        file: t.file,
        modules,
    })
}

/// Turns one module on or off through the same check-and-restart path as a save.
pub fn set_apache_module(state: &AppState, name: &str, on: bool) -> CmdResult<ConfigSaveReport> {
    let t = target(state, "apache")?;
    let old = read_text(&t.path)?;
    let new = set_module(&old, name, on).ok_or_else(|| {
        CmdError::not_found(format!("httpd.conf has no LoadModule line for {name}"))
    })?;
    let reason = format!("turning {name} {}", if on { "on" } else { "off" });
    apply(state, t, &old, new, &reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONF: &str = "ServerRoot \"C:/a/httpd\"\r\nLoadModule rewrite_module modules/mod_rewrite.so\r\n#LoadModule ssl_module modules/mod_ssl.so\r\n  # LoadModule http2_module \"modules/mod_http2.so\"\r\n# LoadModule is how you add modules to Apache\r\nLoadModule php_module \"${PHPDIR}/php8apache.dll\"\r\n";

    #[test]
    fn modules_are_parsed_with_their_state() {
        let m = parse_modules(CONF);
        assert_eq!(
            m,
            [
                (
                    "rewrite_module".to_string(),
                    "modules/mod_rewrite.so".to_string(),
                    true
                ),
                ("ssl_module".into(), "modules/mod_ssl.so".into(), false),
                ("http2_module".into(), "modules/mod_http2.so".into(), false),
                ("php_module".into(), "${PHPDIR}/php8apache.dll".into(), true),
            ]
        );
        assert_eq!(server_root(CONF).as_deref(), Some("C:/a/httpd"));
        assert_eq!(server_root("ServerRoot \"${SRVROOT}\"\n"), None);
    }

    #[test]
    fn modules_toggle_in_place() {
        let on = set_module(CONF, "ssl_module", true).unwrap();
        assert!(on.contains("\r\nLoadModule ssl_module modules/mod_ssl.so\r\n"));
        let on2 = set_module(&on, "http2_module", true).unwrap();
        assert!(
            on2.contains("\r\n  LoadModule http2_module \"modules/mod_http2.so\"\r\n"),
            "indent kept: {on2}"
        );
        let off = set_module(&on2, "rewrite_module", false).unwrap();
        assert!(off.contains("\r\n#LoadModule rewrite_module modules/mod_rewrite.so\r\n"));
        assert_eq!(
            set_module(&off, "rewrite_module", false).unwrap(),
            off,
            "already off"
        );
        assert_eq!(
            set_module(CONF, "rewrite_module", true).unwrap(),
            CONF,
            "already on"
        );
        assert_eq!(set_module(CONF, "nope_module", true), None);
        assert_eq!(parse_modules(&off).iter().filter(|m| m.2).count(), 3);
    }

    #[test]
    fn line_endings_and_php_output() {
        assert_eq!(match_line_endings("a\r\nb\r\n", "a\nc\n"), "a\r\nc\r\n");
        assert_eq!(match_line_endings("a\nb\n", "a\r\nc\n"), "a\nc\n");
        assert!(php_check_failed(
            "PHP:  syntax error, unexpected '=' in C:\\php\\php.ini on line 3\nok"
        ));
        assert!(!php_check_failed("ok"));
    }

    #[test]
    fn defaults_file_from_args() {
        assert_eq!(
            defaults_file(&["--defaults-file=C:/m/my.ini".into()]),
            Some(PathBuf::from("C:/m/my.ini"))
        );
        assert_eq!(defaults_file(&["--console".into()]), None);
    }
}
