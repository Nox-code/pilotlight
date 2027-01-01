//! The Mail page: Mailpit's inbox counts, where each PHP's `mail()` goes (php.ini), and each
//! site's `MAIL_*` settings (.env), with fixes that point both at Mailpit.

use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use crate::error::{CmdError, CmdResult};
use crate::ops::artisan::{env_value, read_env, set_env_value};
use crate::ops::{lifecycle, sites as site_ops};
use crate::state::AppState;
use crate::types::{
    MailFixReport, MailMessage, MailState, MailpitInfo, PhpMail, ServiceState, SiteMail,
};

pub const SERVICE: &str = "mailpit";
const SECTION: &str = "mail function";

/// Mailpit's (web UI port, SMTP port), from its manifest; 8025/1025 when it has none.
pub fn ports(state: &AppState) -> (u16, u16) {
    let svc = state.resolved().into_iter().find(|s| s.name == SERVICE);
    let ui = svc.as_ref().and_then(|s| s.port).unwrap_or(8025);
    let smtp = svc
        .as_ref()
        .and_then(|s| s.extra_ports.first().copied())
        .unwrap_or(1025);
    (ui, smtp)
}

fn installed(state: &AppState) -> bool {
    state
        .resolved()
        .into_iter()
        .any(|s| s.name == SERVICE && s.bin.is_file())
}

fn is_local(host: &str) -> bool {
    matches!(
        host.trim()
            .trim_matches(['"', '\''])
            .to_ascii_lowercase()
            .as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

/// The uncommented `sendmail_path`, if any (PHP ignores ini sections, so any line counts). Pure.
pub fn sendmail_path(ini: &str) -> Option<String> {
    ini.lines()
        .filter_map(|l| {
            let (k, v) = l.trim_start().split_once('=')?;
            (k.trim().eq_ignore_ascii_case("sendmail_path") && !l.trim_start().starts_with(';'))
                .then(|| v.trim().trim_matches('"').to_string())
        })
        .rfind(|v| !v.is_empty())
}

/// Where `mail()` goes with this php.ini, in words, and whether that is Mailpit. Pure.
pub fn php_route(ini: &str, smtp_port: u16) -> (String, bool) {
    if let Some(p) = sendmail_path(ini) {
        let name = Path::new(&p)
            .file_name()
            .map_or(p.clone(), |n| n.to_string_lossy().into_owned());
        let what = if p.to_ascii_lowercase().contains("laragon") {
            format!("Laragon's {name}")
        } else {
            name
        };
        return (format!("goes through {what} (sendmail_path)"), false);
    }
    let host = crate::util::ini::get(ini, SECTION, "SMTP").unwrap_or_else(|| "localhost".into());
    let port = crate::util::ini::get(ini, SECTION, "smtp_port")
        .and_then(|p| p.trim().parse::<u16>().ok())
        .unwrap_or(25);
    if is_local(&host) && port == smtp_port {
        ("goes to Mailpit".into(), true)
    } else {
        (format!("goes to SMTP {host}:{port}"), false)
    }
}

/// php.ini sending mail() to Mailpit: SMTP and smtp_port set, sendmail_path commented out. Pure.
pub fn php_ini_fix(ini: &str, smtp_port: u16) -> String {
    let mut s = crate::util::ini::set(ini, SECTION, "SMTP", "127.0.0.1");
    s = crate::util::ini::set(&s, SECTION, "smtp_port", &smtp_port.to_string());
    s.split_inclusive('\n')
        .map(|l| {
            let t = l.trim_start();
            match t.split_once('=') {
                Some((k, _))
                    if !t.starts_with(';') && k.trim().eq_ignore_ascii_case("sendmail_path") =>
                {
                    format!(";{l}")
                }
                _ => l.to_string(),
            }
        })
        .collect()
}

/// A site's mail settings: (MAIL_MAILER, what that means, whether it is Mailpit). Pure.
pub fn site_route(env: &str, smtp_port: u16) -> (String, String, bool) {
    let mailer = env_value(env, "MAIL_MAILER").unwrap_or_default();
    match mailer.to_ascii_lowercase().as_str() {
        "smtp" => {
            let host = env_value(env, "MAIL_HOST").unwrap_or_default();
            let port = env_value(env, "MAIL_PORT").and_then(|p| p.trim().parse::<u16>().ok());
            if is_local(&host) && port == Some(smtp_port) {
                (mailer, "sends to Mailpit".into(), true)
            } else {
                (
                    mailer,
                    format!(
                        "sends over SMTP to {}:{}",
                        if host.is_empty() { "?" } else { &host },
                        port.map_or("?".into(), |p| p.to_string())
                    ),
                    false,
                )
            }
        }
        "log" => (
            mailer,
            "writes mail to the log instead of sending it".into(),
            false,
        ),
        "array" => (mailer, "keeps mail in memory (tests)".into(), false),
        "" => (mailer, "MAIL_MAILER is not set".into(), false),
        other => (mailer.clone(), format!("sends through {other}"), false),
    }
}

/// .env text pointing Laravel's mailer at Mailpit. Credentials and encryption lines that exist
/// are set to null (Mailpit takes plain, unauthenticated SMTP). Pure.
pub fn env_fix(env: &str, smtp_port: u16) -> String {
    let mut s = set_env_value(env, "MAIL_MAILER", "smtp");
    s = set_env_value(&s, "MAIL_HOST", "127.0.0.1");
    s = set_env_value(&s, "MAIL_PORT", &smtp_port.to_string());
    for k in [
        "MAIL_USERNAME",
        "MAIL_PASSWORD",
        "MAIL_ENCRYPTION",
        "MAIL_SCHEME",
    ] {
        if env_value(&s, k).is_some() {
            s = set_env_value(&s, k, "null");
        }
    }
    s
}

/// Mailpit's message list (`/api/v1/messages`): (total, unread, newest messages). Pure.
pub fn parse_messages(json: &str) -> Option<(u32, u32, Vec<MailMessage>)> {
    let v: Value = serde_json::from_str(json).ok()?;
    let n = |k: &str| v[k].as_u64().map(|x| x as u32);
    let addr = |a: &Value| {
        let name = a["Name"].as_str().unwrap_or("");
        let address = a["Address"].as_str().unwrap_or("");
        if name.is_empty() {
            address.to_string()
        } else {
            name.to_string()
        }
    };
    let recent = v["messages"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|m| MailMessage {
                    id: m["ID"].as_str().unwrap_or("").to_string(),
                    from: addr(&m["From"]),
                    to: m["To"]
                        .as_array()
                        .map(|t| t.iter().map(addr).collect::<Vec<_>>().join(", "))
                        .unwrap_or_default(),
                    subject: m["Subject"].as_str().unwrap_or("").to_string(),
                    created: m["Created"].as_str().unwrap_or("").to_string(),
                    read: m["Read"].as_bool().unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default();
    Some((n("total")?, n("unread")?, recent))
}

fn fetch_messages(ui_port: u16, limit: u32) -> Option<(u32, u32, Vec<MailMessage>)> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(1500)))
        .build()
        .into();
    let url = format!("http://127.0.0.1:{ui_port}/api/v1/messages?limit={limit}");
    let body = agent
        .get(&url)
        .call()
        .ok()?
        .body_mut()
        .read_to_string()
        .ok()?;
    parse_messages(&body)
}

/// Unread count for the sidebar badge; `None` when Mailpit is not running or not answering.
pub fn unread(state: &AppState) -> Option<u32> {
    if state.supervisor.status(SERVICE).state != ServiceState::Running {
        return None;
    }
    fetch_messages(ports(state).0, 0).map(|(_, u, _)| u)
}

pub fn status(state: &AppState) -> MailState {
    let (ui, smtp) = ports(state);
    let svc_state = state.supervisor.status(SERVICE).state;
    let api = if svc_state == ServiceState::Running {
        fetch_messages(ui, 6)
    } else {
        None
    };
    let mailpit = MailpitInfo {
        installed: installed(state),
        state: svc_state,
        smtp_port: smtp,
        inbox_url: format!("http://localhost:{ui}/"),
        unread: api.as_ref().map(|a| a.1),
        total: api.as_ref().map(|a| a.0),
        recent: api.map(|a| a.2).unwrap_or_default(),
    };

    let selected = state.cfg().versions.get("php").cloned();
    let php = crate::php::discover::discover(&state.root())
        .into_iter()
        .map(|v| {
            let dir = crate::php::discover::php_root(&state.root()).join(&v.folder);
            let ini = std::fs::read_to_string(crate::php::ini::ini_path(&dir)).ok();
            let (route, ok) = match &ini {
                Some(t) => php_route(t, smtp),
                None => ("no php.ini (create one on the PHP page)".into(), false),
            };
            PhpMail {
                stack: selected.as_deref() == Some(v.folder.as_str()),
                has_ini: ini.is_some(),
                folder: v.folder,
                version: v.version,
                route,
                ok,
            }
        })
        .collect();

    let sites = site_ops::found(state)
        .into_iter()
        .filter_map(|f| {
            let env = read_env(&f.path)?;
            if !f.laravel && env_value(&env, "MAIL_MAILER").is_none() {
                return None;
            }
            let (mailer, detail, ok) = site_route(&env, smtp);
            Some(SiteMail {
                site: f.name,
                domain: f.domain,
                mailer,
                detail,
                ok,
            })
        })
        .collect();
    MailState {
        mailpit,
        php,
        sites,
    }
}

/// Restarts what runs PHP for the sites (Apache, or php-fcgi under Nginx) if it is running.
fn restart_php_runners(state: &AppState) -> CmdResult<Option<&'static str>> {
    let name = if site_ops::web_server(state) == "nginx" {
        "php-fcgi"
    } else {
        "apache"
    };
    if state.supervisor.status(name).state == ServiceState::Running {
        lifecycle::restart(state, name)?;
        return Ok(Some(if name == "apache" {
            "Apache"
        } else {
            "PHP FastCGI"
        }));
    }
    Ok(None)
}

/// Points php.ini of `folders` (every PHP with a php.ini when empty) at Mailpit, backing each
/// changed file up first, then restarts the PHP runner if it is running.
pub fn fix_php(state: &AppState, folders: &[String]) -> CmdResult<MailFixReport> {
    let (_, smtp) = ports(state);
    let root = crate::php::discover::php_root(&state.root());
    let all: Vec<String> = crate::php::discover::discover(&state.root())
        .into_iter()
        .map(|v| v.folder)
        .collect();
    let targets: Vec<&String> = if folders.is_empty() {
        all.iter().collect()
    } else {
        folders.iter().collect()
    };
    let mut notes = Vec::new();
    let mut changed = 0;
    for folder in targets {
        if !all.contains(folder) {
            return Err(CmdError::not_found(format!("no PHP folder named {folder}")));
        }
        let path = crate::php::ini::ini_path(&root.join(folder));
        let Ok(text) = std::fs::read_to_string(&path) else {
            if !folders.is_empty() {
                return Err(CmdError::not_found(format!(
                    "{} has no php.ini; create it on the PHP page",
                    folder
                )));
            }
            continue;
        };
        let fixed = php_ini_fix(&text, smtp);
        if fixed != text {
            crate::util::fs::backup_file(&path, &state.paths.backups, "sending mail to Mailpit")?;
            crate::util::fs::write_atomic(&path, fixed.as_bytes())?;
            changed += 1;
            if sendmail_path(&text).is_some() {
                notes.push(format!("{folder}: sendmail_path commented out"));
            }
        }
    }
    if changed > 0 {
        notes.insert(0, format!("{changed} php.ini file{} now send{} mail to Mailpit (backups in Pilotlight's backups folder)", if changed == 1 { "" } else { "s" }, if changed == 1 { "s" } else { "" }));
        if let Some(r) = restart_php_runners(state)? {
            notes.push(format!("{r} restarted to load it"));
        }
    }
    Ok(MailFixReport {
        state: status(state),
        notes,
    })
}

/// Points a site's .env at Mailpit (backup first) and clears Laravel's config cache if it has one.
pub fn fix_site(state: &AppState, site: &str) -> CmdResult<MailFixReport> {
    let (_, smtp) = ports(state);
    let f = site_ops::found(state)
        .into_iter()
        .find(|f| f.name == site)
        .ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
    let path = f.path.join(".env");
    let text = read_env(&f.path)
        .ok_or_else(|| CmdError::not_found(format!("{} has no .env", f.domain)))?;
    let fixed = env_fix(&text, smtp);
    let mut notes = Vec::new();
    if fixed != text {
        crate::util::fs::backup_file(&path, &state.paths.backups, "sending mail to Mailpit")?;
        crate::util::fs::write_atomic(&path, fixed.as_bytes())?;
        notes.push(format!(
            "{} sends mail to Mailpit (.env backed up)",
            f.domain
        ));
    }
    if f.laravel
        && f.path
            .join("bootstrap")
            .join("cache")
            .join("config.php")
            .is_file()
    {
        match crate::ops::artisan::run(state, site, &["config:clear".to_string()]) {
            Ok(r) if r.ok => notes.push("Laravel's cached config was cleared".into()),
            _ => notes.push("Laravel's config is cached; run php artisan config:clear".into()),
        }
    }
    Ok(MailFixReport {
        state: status(state),
        notes,
    })
}

/// Mailpit's settings for a new Laravel site's .env, when Mailpit is installed. Pure on `text`.
pub fn new_site_env(state: &AppState, text: &str) -> Option<String> {
    installed(state).then(|| env_fix(text, ports(state).1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LARAGON_INI: &str = "[mail function]\r\nSMTP = localhost\r\nsmtp_port = 25\r\n;sendmail_from = me@example.com\r\nsendmail_path=\"C:/laragon/bin/sendmail/sendmail.exe\"\r\n";

    #[test]
    fn php_routes() {
        assert_eq!(
            php_route(LARAGON_INI, 1025),
            (
                "goes through Laragon's sendmail.exe (sendmail_path)".to_string(),
                false
            )
        );
        assert_eq!(
            php_route(
                "[mail function]\nSMTP = localhost\nsmtp_port = 25\n;sendmail_path =\n",
                1025
            ),
            ("goes to SMTP localhost:25".to_string(), false)
        );
        assert_eq!(
            php_route("[mail function]\nSMTP=127.0.0.1\nsmtp_port=1025\n", 1025),
            ("goes to Mailpit".to_string(), true)
        );
        // nothing set: PHP's defaults
        assert!(!php_route("[PHP]\n", 1025).1);
    }

    #[test]
    fn php_ini_fix_points_at_mailpit_and_keeps_bytes() {
        let out = php_ini_fix(LARAGON_INI, 1025);
        assert_eq!(out, "[mail function]\r\nSMTP =127.0.0.1\r\nsmtp_port =1025\r\n;sendmail_from = me@example.com\r\n;sendmail_path=\"C:/laragon/bin/sendmail/sendmail.exe\"\r\n");
        assert!(php_route(&out, 1025).1);
        assert_eq!(php_ini_fix(&out, 1025), out, "fixing twice changes nothing");
    }

    #[test]
    fn site_routes() {
        let laravel = "MAIL_MAILER=log\nMAIL_SCHEME=null\nMAIL_HOST=127.0.0.1\nMAIL_PORT=2525\nMAIL_USERNAME=null\nMAIL_PASSWORD=null\n";
        assert!(!site_route(laravel, 1025).2);
        assert!(site_route(laravel, 1025).1.contains("log"));
        let fixed = env_fix(laravel, 1025);
        assert_eq!(fixed, "MAIL_MAILER=smtp\nMAIL_SCHEME=null\nMAIL_HOST=127.0.0.1\nMAIL_PORT=1025\nMAIL_USERNAME=null\nMAIL_PASSWORD=null\n");
        assert_eq!(
            site_route(&fixed, 1025),
            ("smtp".to_string(), "sends to Mailpit".to_string(), true)
        );
        assert!(
            !site_route(
                "MAIL_MAILER=smtp\nMAIL_HOST=smtp.mailgun.org\nMAIL_PORT=587\n",
                1025
            )
            .2
        );
        assert_eq!(site_route("APP_NAME=x\n", 1025).1, "MAIL_MAILER is not set");
    }

    #[test]
    fn env_fix_adds_missing_lines_without_inventing_credentials() {
        let out = env_fix("APP_NAME=x\r\nMAIL_MAILER=log\r\n", 1025);
        assert_eq!(
            out,
            "APP_NAME=x\r\nMAIL_MAILER=smtp\r\nMAIL_HOST=127.0.0.1\r\nMAIL_PORT=1025\r\n"
        );
        // old Laravel: MAIL_ENCRYPTION=tls would make Mailpit's plain SMTP fail
        assert!(env_fix("MAIL_ENCRYPTION=tls\n", 1025).contains("MAIL_ENCRYPTION=null"));
    }

    #[test]
    fn mailpit_messages_parse() {
        let json = r#"{"total":3,"unread":2,"count":1,"messages_count":3,"start":0,"tags":[],"messages":[
            {"ID":"abc","Read":false,"From":{"Name":"Laravel","Address":"hello@example.com"},
             "To":[{"Name":"","Address":"a@b.test"},{"Name":"Bo","Address":"bo@b.test"}],
             "Subject":"Reset Password","Created":"2026-11-15T19:00:00.000Z"}]}"#;
        let (total, unread, recent) = parse_messages(json).unwrap();
        assert_eq!((total, unread), (3, 2));
        assert_eq!(recent[0].from, "Laravel");
        assert_eq!(recent[0].to, "a@b.test, Bo");
        assert_eq!(recent[0].subject, "Reset Password");
        assert!(parse_messages("not json").is_none());
    }
}
