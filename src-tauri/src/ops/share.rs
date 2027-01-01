//! Sharing a site on the internet through a tunnel: a Cloudflare quick tunnel (`cloudflared`,
//! installed from Setup, no account) or ngrok (an `ngrok.exe` the user has, with an authtoken).
//!
//! A share is a supervised process with the key `share:<site>` (Job object, console log, crash
//! detection), pointed at the web server on 127.0.0.1 with the site's domain as the Host header
//! so its vhost answers. The public URL is read from the tunnel's own output. Shares are not
//! saved: they stop when Pilotlight quits, even with "keep services running".

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use ts_rs::TS;

use serde::{Deserialize, Serialize};

use crate::error::{CmdError, CmdResult};
use crate::services::manifest::ResolvedService;
use crate::sites::Found;
use crate::state::AppState;
use crate::types::{HealthKind, LogSource, ServiceState, ShareCheck, ShareInfo, SharesState};

pub const PREFIX: &str = "share:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    Cloudflared,
    Ngrok,
}

impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Provider::Cloudflared => "Cloudflare tunnel",
            Provider::Ngrok => "ngrok",
        }
    }
}

/// Which provider each running share uses (shares live only as long as Pilotlight).
static PROVIDERS: Mutex<Option<HashMap<String, Provider>>> = Mutex::new(None);

fn provider_of(site: &str) -> Option<Provider> {
    PROVIDERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()?
        .get(site)
        .copied()
}

fn set_provider(site: &str, p: Option<Provider>) {
    let mut g = PROVIDERS.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    match p {
        Some(p) => map.insert(site.to_string(), p),
        None => map.remove(site),
    };
}

fn sites_with_shares() -> Vec<String> {
    let g = PROVIDERS.lock().unwrap_or_else(|e| e.into_inner());
    let mut v: Vec<String> = g
        .as_ref()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    v.sort();
    v
}

pub fn key(site: &str) -> String {
    format!("{PREFIX}{site}")
}

pub fn parse_key(k: &str) -> Option<&str> {
    k.strip_prefix(PREFIX)
}

/// `bin\cloudflared\cloudflared.exe` in the stack (Setup installs it there), else PATH.
pub fn cloudflared_exe(state: &AppState) -> Option<PathBuf> {
    let p = state
        .root()
        .join("bin")
        .join("cloudflared")
        .join("cloudflared.exe");
    if p.is_file() {
        return Some(p);
    }
    crate::env::fresh::which("cloudflared.exe")
}

/// `bin\ngrok\ngrok.exe` in the stack (where Laragon keeps it), else PATH.
pub fn ngrok_exe(state: &AppState) -> Option<PathBuf> {
    let p = state.root().join("bin").join("ngrok").join("ngrok.exe");
    if p.is_file() {
        return Some(p);
    }
    crate::env::fresh::which("ngrok.exe")
}

/// ngrok's own config file (`ngrok config add-authtoken` writes it).
fn ngrok_config() -> Option<PathBuf> {
    let local =
        std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("ngrok").join("ngrok.yml"));
    let old =
        std::env::var_os("USERPROFILE").map(|d| PathBuf::from(d).join(".ngrok2").join("ngrok.yml"));
    [local, old].into_iter().flatten().find(|p| p.is_file())
}

/// An `authtoken:` line with a value, in ngrok.yml text (pure).
pub fn yml_has_authtoken(text: &str) -> bool {
    text.lines().any(|l| {
        l.trim()
            .strip_prefix("authtoken:")
            .is_some_and(|v| !v.trim().trim_matches(['"', '\'']).is_empty())
    })
}

/// Where ngrok's authtoken comes from: Pilotlight's Settings, or ngrok's own config.
fn ngrok_token_source(state: &AppState) -> Option<&'static str> {
    if !state.cfg().prefs.ngrok_authtoken.trim().is_empty() {
        return Some("settings");
    }
    ngrok_config()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .filter(|t| yml_has_authtoken(t))
        .map(|_| "ngrok")
}

fn log_path(state: &AppState, site: &str) -> PathBuf {
    state.paths.logs.join(format!("share-{site}.log"))
}

fn log_source(state: &AppState, site: &str) -> LogSource {
    LogSource {
        id: format!("share:{site}"),
        label: format!("{site} (sharing)"),
        path: log_path(state, site).to_string_lossy().into_owned(),
    }
}

/// Every share log (for `read_log`), of shares started since Pilotlight opened.
pub fn log_sources(state: &AppState) -> Vec<LogSource> {
    sites_with_shares()
        .iter()
        .map(|s| log_source(state, s))
        .collect()
}

/// The tunnel's command line (pure).
pub fn args(provider: Provider, port: u16, domain: &str) -> Vec<String> {
    let origin = format!("http://127.0.0.1:{port}");
    match provider {
        // --no-autoupdate: Setup updates it; a quick tunnel never touches ~/.cloudflared tunnels
        Provider::Cloudflared => vec![
            "tunnel".into(),
            "--no-autoupdate".into(),
            "--url".into(),
            origin,
            "--http-host-header".into(),
            domain.into(),
        ],
        Provider::Ngrok => vec![
            "http".into(),
            origin,
            format!("--host-header={domain}"),
            "--log=stdout".into(),
            "--log-format=logfmt".into(),
        ],
    }
}

/// The public URL in a tunnel's output since its last start, if it printed one yet (pure).
pub fn find_url(log: &str, provider: Provider) -> Option<String> {
    let run = log
        .rsplit_once("=== pilotlight: starting ")
        .map_or(log, |(_, r)| r);
    let token_end = |s: &str| {
        s.find(|c: char| c.is_whitespace() || matches!(c, '|' | '"' | '\'' | '<' | '>'))
            .unwrap_or(s.len())
    };
    let mut found = None;
    let mut rest = run;
    while let Some(i) = rest.find("https://") {
        let tail = &rest[i..];
        let url = &tail[..token_end(tail)];
        let host = url["https://".len()..]
            .split(['/', ':'])
            .next()
            .unwrap_or("");
        let ok = match provider {
            Provider::Cloudflared => {
                host.ends_with(".trycloudflare.com") && host != "api.trycloudflare.com"
            }
            Provider::Ngrok => rest[..i].ends_with("url=") && host.contains("ngrok"),
        };
        if ok {
            found = Some(url.trim_end_matches('/').to_string());
        }
        rest = &tail[url.len().max(1)..];
    }
    found
}

/// Whether the tunnel is connected, so its URL answers: cloudflared prints its URL before it
/// connects, and a browser that asks DNS too early gets "no such host" cached for minutes (pure).
pub fn connected(log: &str, provider: Provider) -> bool {
    let run = log
        .rsplit_once("=== pilotlight: starting ")
        .map_or(log, |(_, r)| r);
    match provider {
        Provider::Cloudflared => run.contains("Registered tunnel connection"),
        Provider::Ngrok => find_url(run, provider).is_some(),
    }
}

/// The line that says why a tunnel failed, from its output since the last start (pure).
pub fn find_error(log: &str) -> Option<String> {
    let run = log
        .rsplit_once("=== pilotlight: starting ")
        .map_or(log, |(_, r)| r);
    let mut pick = crate::schedule::runner::ErrorPick::default();
    for l in run.lines().skip(1) {
        let l = l.trim();
        // cloudflared prints "<time> ERR <message>", ngrok's logfmt "lvl=eror ... err=..."
        if l.starts_with("ERR ")
            || l.contains(" ERR ")
            || l.contains("lvl=eror")
            || l.contains("lvl=crit")
            || l.starts_with("ERROR:")
            || l.starts_with("ERR_NGROK")
        {
            pick.see(l);
        }
    }
    let p = pick.pick(None);
    (p != "it stopped without an exit code").then_some(p)
}

fn site(state: &AppState, name: &str) -> CmdResult<Found> {
    crate::ops::sites::found(state)
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| CmdError::not_found(format!("no site named {name}")))
}

fn resolve(state: &AppState, f: &Found, provider: Provider) -> CmdResult<ResolvedService> {
    resolve_on(state, f, provider, crate::ops::sites::web_port(state))
}

fn resolve_on(
    state: &AppState,
    f: &Found,
    provider: Provider,
    port: u16,
) -> CmdResult<ResolvedService> {
    let exe = match provider {
        Provider::Cloudflared => cloudflared_exe(state).ok_or_else(|| {
            CmdError::not_found("cloudflared is not installed: install it on the Setup page")
        })?,
        Provider::Ngrok => ngrok_exe(state).ok_or_else(|| {
            CmdError::not_found("ngrok.exe was not found in bin\\ngrok or on PATH")
        })?,
    };
    let mut env = std::collections::BTreeMap::new();
    let token = state.cfg().prefs.ngrok_authtoken.trim().to_string();
    if provider == Provider::Ngrok && !token.is_empty() {
        // the environment, not the command line, which other local processes can read
        env.insert("NGROK_AUTHTOKEN".to_string(), token);
    }
    let k = key(&f.name);
    Ok(ResolvedService {
        name: k.clone(),
        label: format!("Sharing {}", f.domain),
        enabled: true,
        order: 1000,
        version: None,
        versions_dir: None,
        laragon_section: k,
        args: args(provider, port, &f.domain),
        raw_args: None,
        cwd: exe.parent().map(Path::to_path_buf).unwrap_or_default(),
        bin: exe,
        port: None,
        extra_ports: Vec::new(),
        health: HealthKind::Process,
        health_path: "/".into(),
        start_timeout_ms: 3000,
        env,
        pid_file: None,
        main_config: None,
        stop: None,
        logs: Vec::new(),
        console_log: log_path(state, &f.name),
        service_dir: None,
        php_hooks: Vec::new(),
        pool: Vec::new(),
    })
}

// ---- checks ----------------------------------------------------------------------------------

/// `GET /` with the site's Host header: the status code, or why there was none.
fn probe(port: u16, domain: &str) -> Result<u16, String> {
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3))
        .map_err(|e| format!("nothing answers on port {port} ({e})"))?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(20)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
    s.write_all(format!("GET / HTTP/1.1\r\nHost: {domain}\r\nUser-Agent: Pilotlight share check\r\nConnection: close\r\n\r\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64];
    let n = s.read(&mut buf).map_err(|e| format!("no answer: {e}"))?;
    status_code(&String::from_utf8_lossy(&buf[..n])).ok_or_else(|| "the answer was not HTTP".into())
}

/// The code in an HTTP status line (pure).
pub fn status_code(head: &str) -> Option<u16> {
    let mut it = head.split_whitespace();
    it.next().filter(|v| v.starts_with("HTTP/"))?;
    it.next()?.parse().ok()
}

/// Whether a Laravel app trusts proxies, so it builds https:// links behind the tunnel.
fn trusts_proxies(site: &Path) -> bool {
    let app = std::fs::read_to_string(site.join("bootstrap").join("app.php")).unwrap_or_default();
    if app.contains("trustProxies(") {
        return true;
    }
    let mw = std::fs::read_to_string(
        site.join("app")
            .join("Http")
            .join("Middleware")
            .join("TrustProxies.php"),
    )
    .unwrap_or_default();
    mw.contains("$proxies = '*'") || mw.contains("$proxies = \"*\"")
}

/// Laravel 11+: adds `$middleware->trustProxies(at: '*');` at the top of the
/// `->withMiddleware(...)` closure. None when there is no such closure (pure).
pub fn add_trust_proxies(app_php: &str) -> Option<String> {
    let lines: Vec<&str> = app_php.split_inclusive('\n').collect();
    let i = lines.iter().position(|l| {
        l.contains("->withMiddleware(") && l.contains("$middleware") && l.trim_end().ends_with('{')
    })?;
    let indent: String = lines[i].chars().take_while(|c| c.is_whitespace()).collect();
    let nl = if lines[i].ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut out = String::with_capacity(app_php.len() + 64);
    for (n, l) in lines.iter().enumerate() {
        out.push_str(l);
        if n == i {
            out.push_str(&format!("{indent}    // behind a tunnel (Pilotlight's Share): trust X-Forwarded-Proto and -Host{nl}{indent}    $middleware->trustProxies(at: '*');{nl}"));
        }
    }
    Some(out)
}

/// Laravel 10 and older: `protected $proxies;` becomes `protected $proxies = '*';` (pure).
pub fn set_proxies_star(middleware_php: &str) -> Option<String> {
    let at = middleware_php.find("protected $proxies;")?;
    Some(format!(
        "{}protected $proxies = '*';{}",
        &middleware_php[..at],
        &middleware_php[at + "protected $proxies;".len()..]
    ))
}

/// The one-click fix for a Laravel site that does not trust the tunnel (backup first).
pub fn fix_trust_proxies(state: &AppState, name: &str) -> CmdResult<String> {
    let f = site(state, name)?;
    if !f.laravel {
        return Err(CmdError::invalid(format!(
            "{} is not a Laravel site",
            f.domain
        )));
    }
    if trusts_proxies(&f.path) {
        return Ok("it trusts proxies already".into());
    }
    let app = f.path.join("bootstrap").join("app.php");
    let mw = f
        .path
        .join("app")
        .join("Http")
        .join("Middleware")
        .join("TrustProxies.php");
    let (file, new) = match std::fs::read_to_string(&app)
        .ok()
        .and_then(|t| add_trust_proxies(&t))
    {
        Some(n) => (app, n),
        None => {
            let n = std::fs::read_to_string(&mw).ok().and_then(|t| set_proxies_star(&t)).ok_or_else(|| {
                CmdError::invalid("Pilotlight could not find where to add it: add $middleware->trustProxies(at: '*') in bootstrap/app.php yourself")
            })?;
            (mw, n)
        }
    };
    let backup =
        crate::util::fs::backup_file(&file, &state.paths.backups, "trusting proxies for sharing")?;
    crate::util::fs::write_atomic(&file, new.as_bytes())?;
    Ok(format!(
        "changed {} (backup: {})",
        crate::ops::win_path(&file),
        crate::ops::win_path(&backup)
    ))
}

fn check(id: &str, level: &str, label: &str, detail: impl Into<String>) -> ShareCheck {
    ShareCheck {
        id: id.into(),
        level: level.into(),
        label: label.into(),
        detail: detail.into(),
        fix: None,
    }
}

/// What has to be true before a site is shared, and what would look broken to visitors.
pub fn checks(state: &AppState, name: &str, provider: Provider) -> CmdResult<Vec<ShareCheck>> {
    let f = site(state, name)?;
    let mut out = Vec::new();
    match provider {
        Provider::Cloudflared => out.push(match cloudflared_exe(state) {
            Some(p) => check("tool", "ok", "cloudflared", crate::ops::win_path(&p)),
            None => check(
                "tool",
                "fail",
                "cloudflared",
                "not installed: install it on the Setup page (free, no account needed)",
            ),
        }),
        Provider::Ngrok => {
            out.push(match ngrok_exe(state) {
                Some(p) => check("tool", "ok", "ngrok", crate::ops::win_path(&p)),
                None => check(
                    "tool",
                    "fail",
                    "ngrok",
                    "ngrok.exe is not in bin\\ngrok or on PATH: download it from ngrok.com",
                ),
            });
            out.push(match ngrok_token_source(state) {
                Some("settings") => check(
                    "token",
                    "ok",
                    "ngrok authtoken",
                    "from Pilotlight's Settings",
                ),
                Some(_) => check(
                    "token",
                    "ok",
                    "ngrok authtoken",
                    "from ngrok's own ngrok.yml",
                ),
                None => check(
                    "token",
                    "fail",
                    "ngrok authtoken",
                    "ngrok needs your account's authtoken: paste it in Settings",
                ),
            });
        }
    }
    let web = crate::ops::sites::web_server(state);
    let label = crate::ops::sites::web_label(state);
    let port = crate::ops::sites::web_port(state);
    let running = state.supervisor.status(web).state == ServiceState::Running;
    // without its own vhost the tunnel reaches the web server's default site: another site, or
    // a listing of the sites folder
    let vhost = crate::ops::sites::status(state)
        .sites
        .into_iter()
        .find(|s| s.name == f.name)
        .is_some_and(|s| s.vhost);
    if !vhost {
        out.push(check(
            "vhost",
            "fail",
            "The site has its own vhost",
            format!("not yet, so visitors would get whatever {label} serves by default (maybe another site): press Apply on the Sites page first"),
        ));
    }
    match probe(port, &f.domain) {
        Ok(code) if code >= 500 => out.push(check(
            "answers",
            "warn",
            "The site answers",
            format!("with HTTP {code}: visitors will see that error too"),
        )),
        Ok(code) => out.push(check(
            "answers",
            "ok",
            "The site answers",
            format!("HTTP {code} from {label} on port {port}"),
        )),
        Err(_) if !running => out.push(check(
            "answers",
            "fail",
            "The site answers",
            format!("{label} is not running: start it on the Dashboard"),
        )),
        Err(e) => out.push(check("answers", "fail", "The site answers", e)),
    }
    if f.laravel {
        if trusts_proxies(&f.path) {
            out.push(check(
                "proxies",
                "ok",
                "Laravel trusts the tunnel",
                "links and assets use the public https:// address",
            ));
        } else {
            let mut c = check(
                "proxies",
                "warn",
                "Laravel does not trust the tunnel",
                "it builds http:// links behind the https:// tunnel, so browsers block its CSS and JS. The fix adds trustProxies(at: '*') to bootstrap/app.php (backup first).",
            );
            c.fix = Some("trustProxies".into());
            out.push(c);
        }
        if f.path.join("public").join("hot").is_file() {
            out.push(check("vite", "warn", "Vite's dev server is running", "visitors cannot reach it, so pages load without CSS and JS: stop Vite and run npm run build"));
        }
        let app_url = crate::ops::artisan::read_env(&f.path)
            .and_then(|t| crate::ops::artisan::env_value(&t, "APP_URL"))
            .unwrap_or_default();
        if !app_url.is_empty() {
            out.push(check("appurl", "ok", "APP_URL stays", format!("{app_url}: pages use the tunnel's address; links built outside a request (mail, queued jobs) still use APP_URL")));
        }
    }
    Ok(out)
}

// ---- start, stop, list --------------------------------------------------------------------------

fn info(state: &AppState, site: &str, provider: Provider) -> ShareInfo {
    let st = state.supervisor.status(&key(site));
    let text = std::fs::read(log_path(state, site))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let live = matches!(st.state, ServiceState::Starting | ServiceState::Running);
    let domain = crate::ops::sites::found(state)
        .into_iter()
        .find(|s| s.name == site)
        .map(|s| s.domain)
        .unwrap_or_else(|| site.to_string());
    let url = if live {
        find_url(&text, provider)
    } else {
        None
    };
    let ready = url.is_some() && connected(&text, provider);
    let error = match st.state {
        ServiceState::Crashed => find_error(&text).or_else(|| {
            st.last_error
                .as_ref()
                .and_then(|e| e.lines().next().map(str::to_string))
        }),
        _ if live && url.is_none() => find_error(&text),
        _ => None,
    };
    ShareInfo {
        site: site.to_string(),
        domain,
        provider,
        label: provider.label().into(),
        state: st.state,
        url,
        ready,
        error,
        started_at: st.started_at,
        log: log_source(state, site),
    }
}

pub fn list(state: &AppState) -> SharesState {
    SharesState {
        cloudflared: cloudflared_exe(state).map(|p| crate::ops::win_path(&p)),
        ngrok: ngrok_exe(state).map(|p| crate::ops::win_path(&p)),
        ngrok_token: ngrok_token_source(state).is_some(),
        shares: sites_with_shares()
            .into_iter()
            .filter_map(|s| provider_of(&s).map(|p| info(state, &s, p)))
            .collect(),
    }
}

/// Starts sharing a site once the checks that must pass do.
pub fn start(state: &AppState, name: &str, provider: Provider) -> CmdResult<ShareInfo> {
    let f = site(state, name)?;
    if let Some(c) = checks(state, name, provider)?
        .into_iter()
        .find(|c| c.level == "fail")
    {
        return Err(CmdError::invalid(format!("{}: {}", c.label, c.detail)));
    }
    let k = key(name);
    if matches!(
        state.supervisor.status(&k).state,
        ServiceState::Starting | ServiceState::Running
    ) {
        return Err(CmdError::Busy(format!("{} is shared already", f.domain)));
    }
    let svc = resolve(state, &f, provider)?;
    // a fresh log, so the URL and errors shown are this run's
    let _ = std::fs::remove_file(&svc.console_log);
    set_provider(name, Some(provider));
    state.supervisor.start(&svc)?;
    Ok(info(state, name, provider))
}

pub fn stop(state: &AppState, name: &str) {
    state.supervisor.terminate_unchecked(&key(name));
    set_provider(name, None);
}

/// Every share stops when Pilotlight quits (a public URL should not outlive the app showing it).
pub fn stop_all(state: &AppState) {
    for s in sites_with_shares() {
        stop(state, &s);
    }
}

/// "Sharing ally.test" for crash messages, if `k` is a share.
pub fn label_of(k: &str) -> Option<String> {
    parse_key(k).map(|s| format!("Sharing {s}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tunnel_command_lines() {
        assert_eq!(
            args(Provider::Cloudflared, 80, "ally.test"),
            [
                "tunnel",
                "--no-autoupdate",
                "--url",
                "http://127.0.0.1:80",
                "--http-host-header",
                "ally.test"
            ]
        );
        assert_eq!(
            args(Provider::Ngrok, 8080, "a.test"),
            [
                "http",
                "http://127.0.0.1:8080",
                "--host-header=a.test",
                "--log=stdout",
                "--log-format=logfmt"
            ]
        );
    }

    #[test]
    fn finds_the_public_url_of_this_run() {
        let cf = "\n=== pilotlight: starting share:ally at 1 ===\n2026-11-17T18:00:00Z INF Requesting new quick Tunnel on trycloudflare.com...\n\
                  2026-11-17T18:00:02Z INF +--------------------------------------------------------------------------------------------+\n\
                  2026-11-17T18:00:02Z INF |  https://ending-quiet-ridge-plates.trycloudflare.com                                       |\n\
                  2026-11-17T18:00:02Z INF +--------------------------------------------------------------------------------------------+\n";
        assert_eq!(
            find_url(cf, Provider::Cloudflared).as_deref(),
            Some("https://ending-quiet-ridge-plates.trycloudflare.com")
        );
        let older = format!("=== pilotlight: starting share:ally at 0 ===\nINF |  https://old-one.trycloudflare.com |\n{cf}");
        assert_eq!(
            find_url(&older, Provider::Cloudflared).as_deref(),
            Some("https://ending-quiet-ridge-plates.trycloudflare.com")
        );
        assert_eq!(find_url("=== pilotlight: starting x ===\nINF |  https://old-one.trycloudflare.com |\n=== pilotlight: starting x ===\nINF Requesting\n", Provider::Cloudflared), None);
        assert_eq!(
            find_url(
                "see https://api.trycloudflare.com/tunnel",
                Provider::Cloudflared
            ),
            None
        );

        let ng = "t=2026-11-17T18:00:00+0000 lvl=info msg=\"started tunnel\" obj=tunnels name=command_line addr=http://127.0.0.1:80 url=https://ab12-81-2-3-4.ngrok-free.app\n";
        assert_eq!(
            find_url(ng, Provider::Ngrok).as_deref(),
            Some("https://ab12-81-2-3-4.ngrok-free.app")
        );
        assert_eq!(
            find_url(
                "lvl=info msg=\"open https://dashboard.ngrok.com/x\"",
                Provider::Ngrok
            ),
            None
        );
    }

    #[test]
    fn ready_only_once_connected() {
        let printed =
            "=== pilotlight: starting share:a at 1 ===\nINF |  https://a-b-c.trycloudflare.com |\n";
        assert!(!connected(printed, Provider::Cloudflared));
        let joined = format!(
            "{printed}INF Registered tunnel connection connIndex=0 location=lhr20 protocol=quic\n"
        );
        assert!(connected(&joined, Provider::Cloudflared));
        let earlier = format!("INF Registered tunnel connection connIndex=0\n{printed}");
        assert!(
            !connected(&earlier, Provider::Cloudflared),
            "a previous run's connection does not count"
        );
        assert!(connected(
            "lvl=info msg=\"started tunnel\" url=https://x.ngrok-free.app",
            Provider::Ngrok
        ));
    }

    #[test]
    fn finds_why_a_tunnel_failed() {
        let log = "=== pilotlight: starting share:a at 1 ===\nINF Requesting new quick Tunnel\nERR failed to request quick Tunnel: Post \"https://api.trycloudflare.com/tunnel\": dial tcp: no such host\n";
        assert!(find_error(log)
            .unwrap()
            .contains("failed to request quick Tunnel"));
        let ng = "=== pilotlight: starting share:a at 1 ===\nt=1 lvl=eror msg=\"failed to reconnect session\" err=\"authentication failed: The authtoken you specified is invalid\"\n";
        assert!(find_error(ng).unwrap().contains("authtoken"));
        assert_eq!(
            find_error("=== pilotlight: starting share:a at 1 ===\nINF all good\n"),
            None
        );
    }

    #[test]
    fn reads_status_lines_and_ngrok_configs() {
        assert_eq!(status_code("HTTP/1.1 302 Found\r\nLocation: /"), Some(302));
        assert_eq!(status_code("HTTP/1.0 500 Internal"), Some(500));
        assert_eq!(status_code("SSH-2.0"), None);
        assert!(yml_has_authtoken("version: \"2\"\nauthtoken: 2abcDEF\n"));
        assert!(yml_has_authtoken(
            "version: 3\nagent:\n    authtoken: 2abc\n"
        ));
        assert!(!yml_has_authtoken("version: \"2\"\nauthtoken: \"\"\n"));
    }

    /// Live: installs cloudflared into the scratch stack made by `install::tests::live_serve`
    /// (if it is not there), then shares a one-line page served by this test on a free port,
    /// so nothing else is exposed. Fetches it through the public URL, then stops the tunnel.
    /// No web server, no hosts, no sites apply.
    /// `PILOTLIGHT_LIVE_SERVE=<that folder> cargo test live_share -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_share() {
        use crate::config::AppPaths;
        use std::time::Instant;
        let base = PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
        let paths = AppPaths::from_home(base.join("home"), false);
        let cfg = crate::config::load(&paths).unwrap();
        let state = AppState::new(paths, cfg);
        if !state
            .root()
            .join("bin")
            .join("cloudflared")
            .join("cloudflared.exe")
            .is_file()
        {
            let r = crate::install::install(&state, crate::types::Tool::Cloudflared, None, &|p| {
                if let Some(l) = p.line {
                    println!("install: {l}");
                }
            });
            println!("install: {r:?}");
            r.unwrap();
        }
        assert!(
            cloudflared_exe(&state).unwrap().starts_with(state.root()),
            "the stack's copy"
        );

        // a page only this test serves
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let hosts = std::sync::Arc::new(Mutex::new(Vec::<String>::new()));
        let seen = hosts.clone();
        std::thread::spawn(move || {
            for mut s in listener.incoming().flatten() {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                if let Some(h) = req.lines().find_map(|l| {
                    l.strip_prefix("Host: ")
                        .or_else(|| l.strip_prefix("host: "))
                }) {
                    seen.lock().unwrap().push(h.trim().to_string());
                }
                let body = "pilotlight share live test";
                let _ = s.write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            }
        });
        assert_eq!(probe(port, "sharetest.test"), Ok(200));

        let f = Found {
            name: "sharetest".into(),
            domain: "sharetest.test".into(),
            path: base.clone(),
            doc_root: base.clone(),
            laravel: false,
        };
        let svc = resolve_on(&state, &f, Provider::Cloudflared, port).unwrap();
        let _ = std::fs::remove_file(&svc.console_log);
        set_provider("sharetest", Some(Provider::Cloudflared));
        state.supervisor.start(&svc).unwrap();
        let t0 = Instant::now();
        let url = loop {
            let i = info(&state, "sharetest", Provider::Cloudflared);
            if let (Some(u), true) = (&i.url, i.ready) {
                break u.clone();
            }
            assert!(i.state != ServiceState::Crashed, "crashed: {:?}", i.error);
            assert!(
                t0.elapsed() < Duration::from_secs(60),
                "no URL after a minute: {:?}",
                i.error
            );
            std::thread::sleep(Duration::from_millis(500));
        };
        println!("public URL: {url} after {:?}", t0.elapsed());
        // ask 1.1.1.1 and pin the address for curl, so this PC's DNS cache is never asked
        // (and never caches "no such host" for a name that is seconds old)
        let host = url.trim_start_matches("https://").to_string();
        let mut body = String::new();
        for _ in 0..30 {
            let ns = crate::util::cmd::background("nslookup")
                .args([&host, "1.1.1.1"])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            let ip = ns
                .split_once(&host)
                .map(|(_, after)| after)
                .unwrap_or("")
                .split_whitespace()
                .find(|w| w.parse::<std::net::Ipv4Addr>().is_ok())
                .map(str::to_string);
            if let Some(ip) = ip {
                let out = crate::util::cmd::background("curl.exe")
                    .args([
                        "-s",
                        "--max-time",
                        "15",
                        "--resolve",
                        &format!("{host}:443:{ip}"),
                        &url,
                    ])
                    .output();
                body = out
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                    .unwrap_or_default();
                if body.contains("pilotlight share live test") {
                    break;
                }
                println!("via {ip}: {}", body.chars().take(200).collect::<String>());
            } else {
                println!("not in DNS yet");
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        stop(&state, "sharetest");
        println!("hosts seen: {:?}", hosts.lock().unwrap());
        assert!(
            body.contains("pilotlight share live test"),
            "fetched through the tunnel: {body:?}"
        );
        assert!(
            hosts.lock().unwrap().iter().any(|h| h == "sharetest.test"),
            "the vhost's Host header"
        );
        assert_eq!(
            state.supervisor.status("share:sharetest").state,
            ServiceState::Stopped
        );
        assert!(list(&state).shares.is_empty());
    }

    #[test]
    fn laravel_is_told_to_trust_the_tunnel() {
        let app = "<?php\n\nreturn Application::configure(basePath: dirname(__DIR__))\n    ->withMiddleware(function (Middleware $middleware): void {\n        //\n    })\n    ->withExceptions(function (Exceptions $exceptions): void {\n        //\n    })->create();\n";
        let out = add_trust_proxies(app).unwrap();
        assert!(out.contains("    ->withMiddleware(function (Middleware $middleware): void {\n        // behind a tunnel (Pilotlight's Share): trust X-Forwarded-Proto and -Host\n        $middleware->trustProxies(at: '*');\n        //\n    })"));
        let crlf = app.replace('\n', "\r\n");
        assert!(add_trust_proxies(&crlf)
            .unwrap()
            .contains("$middleware->trustProxies(at: '*');\r\n"));
        assert_eq!(add_trust_proxies("<?php\nreturn $app;\n"), None);

        let old = "class TrustProxies extends Middleware\n{\n    protected $proxies;\n\n    protected $headers = 0;\n}\n";
        assert!(set_proxies_star(old)
            .unwrap()
            .contains("    protected $proxies = '*';\n\n    protected $headers"));
        assert_eq!(set_proxies_star("protected $proxies = ['10.0.0.1'];"), None);
    }
}
