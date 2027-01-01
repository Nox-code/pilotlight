//! Redis for Laravel sites: does the app point at Pilotlight's Redis, and can it talk to it (the
//! phpredis extension, which PHP for Windows does not ship, or the predis package)? Plus the
//! .env fix (backup first).

use std::path::Path;

use crate::error::{CmdError, CmdResult};
use crate::ops::artisan::{env_value, read_env, set_env_value};
use crate::ops::sites as site_ops;
use crate::state::AppState;
use crate::types::{ServiceState, SiteRedis};

pub const SERVICE: &str = "redis";
const DEFAULT_PORT: u16 = 6379;

fn unquote(v: &str) -> String {
    v.trim().trim_matches(['"', '\'']).to_string()
}

fn is_local(host: &str) -> bool {
    matches!(
        unquote(host).to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "::1"
    )
}

/// The cache key the app reads: `CACHE_STORE` (Laravel 11+), else `CACHE_DRIVER` when only
/// that one is there (Laravel 10 and older). Pure.
pub fn cache_key(env: &str) -> &'static str {
    if env_value(env, "CACHE_STORE").is_none() && env_value(env, "CACHE_DRIVER").is_some() {
        "CACHE_DRIVER"
    } else {
        "CACHE_STORE"
    }
}

/// What the .env says about Redis (pure): (client, cache, session, queue, points at this port).
/// Unset REDIS_CLIENT/HOST/PORT take Laravel's defaults (phpredis, 127.0.0.1, 6379).
pub fn read(
    env: &str,
    port: u16,
) -> (String, Option<String>, Option<String>, Option<String>, bool) {
    let client = env_value(env, "REDIS_CLIENT")
        .map(|v| unquote(&v))
        .filter(|v| !v.is_empty() && v != "null")
        .unwrap_or_else(|| "phpredis".into());
    let get = |k: &str| env_value(env, k).map(|v| unquote(&v));
    let host_ok = get("REDIS_HOST").is_none_or(|h| is_local(&h));
    let port_ok = get("REDIS_PORT")
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(DEFAULT_PORT)
        == port;
    (
        client,
        get(cache_key(env)),
        get("SESSION_DRIVER"),
        get("QUEUE_CONNECTION"),
        host_ok && port_ok,
    )
}

/// .env text pointing Laravel at Pilotlight's Redis with `client`, and the cache at Redis when
/// `cache`. Pure.
pub fn env_fix(env: &str, port: u16, client: &str, cache: bool) -> String {
    let mut s = set_env_value(env, "REDIS_CLIENT", client);
    s = set_env_value(&s, "REDIS_HOST", "127.0.0.1");
    s = set_env_value(&s, "REDIS_PORT", &port.to_string());
    if cache {
        s = set_env_value(&s, cache_key(env), "redis");
    }
    s
}

/// The client to write (pure): phpredis when the extension is loaded, else predis when the
/// package is there, else none (install predis first).
pub fn usable_client(phpredis: bool, predis: bool) -> Option<&'static str> {
    if phpredis {
        Some("phpredis")
    } else if predis {
        Some("predis")
    } else {
        None
    }
}

fn port(state: &AppState) -> u16 {
    state
        .service(SERVICE)
        .ok()
        .and_then(|s| s.port)
        .unwrap_or(DEFAULT_PORT)
}

fn installed(state: &AppState) -> bool {
    state.service(SERVICE).is_ok_and(|s| s.bin.is_file())
}

/// The site's PHP loads the redis extension (`php -m`).
fn has_phpredis(state: &AppState, site: &str) -> bool {
    let dir = site_ops::site_php_dir(state, site).or_else(|| {
        state
            .cfg()
            .versions
            .get("php")
            .map(|v| crate::php::discover::php_root(&state.root()).join(v))
    });
    dir.and_then(|d| crate::ops::new_site::php_modules(&d.join("php.exe")))
        .is_some_and(|m| m.iter().any(|x| x == "redis"))
}

fn has_predis(site_dir: &Path) -> bool {
    site_dir
        .join("vendor")
        .join("predis")
        .join("predis")
        .is_dir()
}

pub fn site_status(state: &AppState, site: &str) -> CmdResult<SiteRedis> {
    let f = site_ops::found(state)
        .into_iter()
        .find(|f| f.name == site)
        .ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
    let p = port(state);
    let env = read_env(&f.path).unwrap_or_default();
    let (client, cache, session, queue, points_here) = read(&env, p);
    Ok(SiteRedis {
        installed: installed(state),
        running: state.supervisor.status(SERVICE).state == ServiceState::Running,
        port: p,
        has_env: f.path.join(".env").is_file(),
        phpredis: has_phpredis(state, site),
        predis: has_predis(&f.path),
        client,
        cache,
        session,
        queue,
        points_here,
    })
}

/// Points the site's .env at Pilotlight's Redis (and its cache at Redis when `cache`), backing it
/// up first, then clears Laravel's cached config if there is one. Refuses when the app has no
/// way to talk to Redis yet.
pub fn fix_site(state: &AppState, site: &str, cache: bool) -> CmdResult<(SiteRedis, Vec<String>)> {
    let st = site_status(state, site)?;
    let f = site_ops::found(state)
        .into_iter()
        .find(|f| f.name == site)
        .ok_or_else(|| CmdError::not_found(format!("no site named {site}")))?;
    let client = usable_client(st.phpredis, st.predis).ok_or_else(|| {
        CmdError::invalid(format!(
            "{} cannot talk to Redis yet: install predis first (or enable the phpredis extension)",
            f.domain
        ))
    })?;
    let path = f.path.join(".env");
    let text = read_env(&f.path)
        .ok_or_else(|| CmdError::not_found(format!("{} has no .env", f.domain)))?;
    let fixed = env_fix(&text, st.port, client, cache);
    let mut notes = Vec::new();
    if fixed != text {
        crate::util::fs::backup_file(&path, &state.paths.backups, "moving the site to Redis")?;
        crate::util::fs::write_atomic(&path, fixed.as_bytes())?;
        notes.push(format!(
            "{} uses Pilotlight's Redis through {client}{} (.env backed up)",
            f.domain,
            if cache { ", cache included" } else { "" }
        ));
    }
    if f.path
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
    Ok((site_status(state, site)?, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    const L11: &str = "APP_NAME=Laravel\nCACHE_STORE=database\nSESSION_DRIVER=database\nQUEUE_CONNECTION=database\n\nREDIS_CLIENT=phpredis\nREDIS_HOST=127.0.0.1\nREDIS_PASSWORD=null\nREDIS_PORT=6379\n";

    #[test]
    fn reads_what_the_app_uses() {
        let (client, cache, session, queue, here) = read(L11, 6379);
        assert_eq!(client, "phpredis");
        assert_eq!(
            (cache.as_deref(), session.as_deref(), queue.as_deref()),
            (Some("database"), Some("database"), Some("database"))
        );
        assert!(here);
        assert!(!read(L11, 6380).4, "another port");
        assert!(!read("REDIS_HOST=redis\n", 6379).4, "a Docker host name");
        // nothing set: Laravel's defaults
        let (client, cache, _, _, here) = read("APP_NAME=x\n", 6379);
        assert_eq!((client.as_str(), cache, here), ("phpredis", None, true));
        // Laravel 10 names the cache CACHE_DRIVER
        assert_eq!(read("CACHE_DRIVER=file\n", 6379).1.as_deref(), Some("file"));
    }

    fn talk(port: u16, say: &[u8]) -> String {
        use std::io::{Read, Write};
        let Ok(mut c) = std::net::TcpStream::connect(("127.0.0.1", port)) else {
            return String::new();
        };
        let _ = c.set_read_timeout(Some(std::time::Duration::from_secs(5)));
        let _ = c.write_all(say);
        let mut buf = [0u8; 256];
        let n = c.read(&mut buf).unwrap_or(0);
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }

    /// `PILOTLIGHT_LIVE_SERVE=<a live_serve folder>`: installs Redis and Memcached into its stack
    /// (from their GitHub releases, SHA-256 checked) if missing, checks the install turned both
    /// services on, starts them, talks to each over TCP, points a scratch Laravel-shaped site's
    /// .env at Redis, and stops them.
    #[test]
    #[ignore]
    fn live_caches() {
        use crate::config::AppPaths;
        use crate::types::Tool;
        let base = std::path::PathBuf::from(std::env::var("PILOTLIGHT_LIVE_SERVE").unwrap());
        let paths = AppPaths::from_home(base.join("home"), false);
        crate::seed::seed_defaults(&paths).unwrap();
        let cfg = crate::config::load(&paths).unwrap();
        let state = AppState::new(paths, cfg);
        let root = state.root();
        for (tool, key, exe) in [
            (Tool::Redis, "redis", "redis-server.exe"),
            (Tool::Memcached, "memcached", "memcached.exe"),
        ] {
            if crate::install::detect::version_folders(&root.join("bin").join(key), exe).is_empty()
            {
                let r = crate::install::install(&state, tool, None, &|_| {})
                    .unwrap_or_else(|e| panic!("{tool:?}: {e}"));
                println!(
                    "{tool:?} {}: notes {:?} warnings {:?}",
                    r.version, r.notes, r.warnings
                );
                assert!(r.warnings.is_empty(), "{tool:?}: {:?}", r.warnings);
            }
            let e = state
                .entries()
                .into_iter()
                .find(|e| e.info.name == key)
                .unwrap();
            assert!(e.info.enabled, "{key} turned on");
        }
        crate::ops::lifecycle::start(&state, "redis").unwrap();
        crate::ops::lifecycle::start(&state, "memcached").unwrap();
        let t = std::time::Instant::now();
        let (mut pong, mut ver) = (String::new(), String::new());
        while t.elapsed() < std::time::Duration::from_secs(15)
            && (!pong.contains("PONG") || !ver.starts_with("VERSION"))
        {
            pong = talk(6379, b"PING\r\n");
            ver = talk(11211, b"version\r\n");
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        println!("redis: {pong:?} memcached: {ver:?}");
        assert!(pong.contains("PONG"), "{pong}");
        assert!(ver.starts_with("VERSION"), "{ver}");
        // a remote client is refused: Redis only listens on loopback
        let conf = std::fs::read_to_string(
            root.join("bin")
                .join("redis")
                .join(state.cfg().versions.get("redis").unwrap())
                .join("redis.windows.conf"),
        )
        .unwrap();
        assert!(conf.contains("bind 127.0.0.1"));

        // a Laravel-shaped site with predis "installed" (just its folder) and no client set up
        let site = root.join("www").join("kl-redis");
        std::fs::create_dir_all(site.join("vendor").join("predis").join("predis")).unwrap();
        std::fs::write(site.join("artisan"), "").unwrap();
        std::fs::write(
            site.join(".env"),
            L11.replace("REDIS_PORT=6379", "REDIS_PORT=6380"),
        )
        .unwrap();
        let st = site_status(&state, "kl-redis").unwrap();
        println!("before: {st:?}");
        assert!(st.installed && st.running && st.predis && !st.points_here);
        let (st, notes) = fix_site(&state, "kl-redis", true).unwrap();
        println!("after: {st:?} {notes:?}");
        assert!(st.points_here && st.client == "predis" && st.cache.as_deref() == Some("redis"));

        crate::ops::lifecycle::stop(&state, "redis").unwrap();
        crate::ops::lifecycle::stop(&state, "memcached").unwrap();
        std::fs::remove_dir_all(&site).unwrap();
    }

    #[test]
    fn fix_sets_client_host_port_and_maybe_the_cache() {
        let out = env_fix(L11, 6379, "predis", true);
        assert!(
            out.contains("REDIS_CLIENT=predis\n")
                && out.contains("CACHE_STORE=redis\n")
                && out.contains("SESSION_DRIVER=database\n")
        );
        let out = env_fix(L11, 6379, "phpredis", false);
        assert!(out.contains("CACHE_STORE=database\n"));
        let l10 = env_fix(
            "CACHE_DRIVER=file\nREDIS_HOST=127.0.0.1\n",
            6390,
            "predis",
            true,
        );
        assert!(
            l10.contains("CACHE_DRIVER=redis")
                && !l10.contains("CACHE_STORE")
                && l10.contains("REDIS_PORT=6390"),
            "{l10}"
        );
        assert_eq!(usable_client(false, false), None);
        assert_eq!(usable_client(false, true), Some("predis"));
        assert_eq!(usable_client(true, true), Some("phpredis"));
    }
}
