//! The PHP pool behind Nginx (pure). On Windows php-cgi cannot fork children
//! (`PHP_FCGI_CHILDREN` is ignored), so the `php-fcgi` service runs N separate php-cgi
//! processes, each on its own port, and Nginx spreads requests over them through an
//! `upstream`. A site pinned to another PHP version gets its own upstream and processes.
//!
//! Ports count up from the manifest's port (9001) and skip Xdebug's 9003, so a debugger
//! listening in the IDE never collides with PHP itself.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::manifest::ResolvedService;

/// Xdebug 3's default client port: never handed to a php-cgi.
pub const XDEBUG_PORT: u16 = 9003;
/// The upstream every site uses unless it is pinned to another PHP version.
pub const MAIN_UPSTREAM: &str = "pilotlight_php";
/// The service this applies to.
pub const SERVICE: &str = "php-fcgi";
/// Bounds for the process count (per PHP version).
pub const MIN_PROCESSES: u32 = 1;
pub const MAX_PROCESSES: u32 = 16;
pub const DEFAULT_PROCESSES: u32 = 4;

/// One php-cgi process of the pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolMember {
    pub bin: PathBuf,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
    pub port: u16,
}

/// One Nginx upstream: a PHP folder and the ports serving it. An upstream for a pinned folder
/// that is also the stack's PHP shares the main ports (`alias`), so no process runs twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    pub name: String,
    pub folder: String,
    pub ports: Vec<u16>,
    pub alias: bool,
}

/// `pilotlight_php_<folder>` with everything but ASCII letters and digits turned into `_`.
pub fn upstream_name(folder: &str) -> String {
    let slug: String = folder
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    format!("{MAIN_UPSTREAM}_{slug}")
}

/// `n` ports from `start` upwards, skipping [`XDEBUG_PORT`] and `taken`.
fn next_ports(start: &mut u32, n: u32, taken: &[u16]) -> Vec<u16> {
    let mut out = Vec::new();
    while out.len() < n as usize && *start <= u16::MAX as u32 {
        let p = *start as u16;
        *start += 1;
        if p != XDEBUG_PORT && !taken.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// The upstreams for the stack's PHP (`main`) and every distinct pinned folder (sorted).
/// `processes` is clamped to the allowed range.
pub fn plan(base: u16, processes: u32, main: &str, pinned: &[String]) -> Vec<Upstream> {
    let n = processes.clamp(MIN_PROCESSES, MAX_PROCESSES);
    let mut next = base as u32;
    let main_ports = next_ports(&mut next, n, &[]);
    let mut out = vec![Upstream {
        name: MAIN_UPSTREAM.into(),
        folder: main.into(),
        ports: main_ports.clone(),
        alias: false,
    }];
    let mut folders: Vec<&String> = pinned.iter().collect();
    folders.sort();
    folders.dedup();
    for f in folders {
        let alias = f.eq_ignore_ascii_case(main);
        let ports = if alias {
            main_ports.clone()
        } else {
            next_ports(&mut next, n, &[])
        };
        out.push(Upstream {
            name: upstream_name(f),
            folder: f.clone(),
            ports,
            alias,
        });
    }
    out
}

/// Every port the pool listens on (main first, aliases not repeated).
pub fn all_ports(upstreams: &[Upstream]) -> Vec<u16> {
    upstreams
        .iter()
        .filter(|u| !u.alias)
        .flat_map(|u| u.ports.iter().copied())
        .collect()
}

/// The upstream a site uses: its pinned folder's when the plan has one, else the main one.
pub fn upstream_for<'a>(upstreams: &'a [Upstream], pinned: Option<&str>) -> &'a str {
    pinned
        .and_then(|f| {
            upstreams
                .iter()
                .skip(1)
                .find(|u| u.folder.eq_ignore_ascii_case(f))
        })
        .map_or(MAIN_UPSTREAM, |u| u.name.as_str())
}

/// The processes to run (pure): the resolved `php-fcgi` command repeated per port, with the
/// port in its args, its PHP folder swapped in for pinned upstreams, and
/// `PHP_FCGI_MAX_REQUESTS` set (0 = never exit on a count). The counts are staggered (N, N+1,
/// ...) so that processes Nginx feeds in turn do not all exit at the same moment.
///
/// `main_dir` is the resolved `{php_dir}` as written in `args`/`env`/`cwd`; `php_root` holds
/// the PHP folders.
pub fn members(
    upstreams: &[Upstream],
    base: u16,
    main_dir: &str,
    php_root: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    max_requests: u32,
) -> Vec<PoolMember> {
    let base_addr = format!(":{base}");
    let mut out = Vec::new();
    for (i, u) in upstreams.iter().enumerate().filter(|(_, u)| !u.alias) {
        let dir: String = if i == 0 {
            main_dir.to_string()
        } else {
            format!("{}/{}", php_root.trim_end_matches(['/', '\\']), u.folder)
        };
        let swap = |s: &str| {
            if i == 0 || main_dir.is_empty() {
                s.to_string()
            } else {
                s.replace(main_dir, &dir)
            }
        };
        let mut env: BTreeMap<String, String> =
            env.iter().map(|(k, v)| (k.clone(), swap(v))).collect();
        if env.contains_key("PHPRC") {
            env.insert("PHPRC".into(), dir.clone());
        }
        for (j, &port) in u.ports.iter().enumerate() {
            let limit = if max_requests == 0 {
                0
            } else {
                max_requests.saturating_add(j as u32)
            };
            env.insert("PHP_FCGI_MAX_REQUESTS".into(), limit.to_string());
            let args: Vec<String> = args
                .iter()
                .map(|a| swap(a))
                .map(|a| {
                    if a.ends_with(&base_addr) {
                        format!("{}:{port}", &a[..a.len() - base_addr.len()])
                    } else {
                        a
                    }
                })
                .collect();
            out.push(PoolMember {
                bin: Path::new(&dir).join("php-cgi.exe"),
                args,
                env: env.clone(),
                cwd: PathBuf::from(&dir),
                port,
            });
        }
    }
    out
}

/// The upstreams for a resolved `php-fcgi` service: its PHP (the folder `bin` sits in) plus
/// the pinned folders that still have php-cgi.exe. Empty when the service has no port or no
/// PHP folder.
pub fn plan_for(
    svc: &ResolvedService,
    processes: u32,
    pinned: &[String],
    has_cgi: &dyn Fn(&Path) -> bool,
) -> Vec<Upstream> {
    let (Some(base), Some(main_dir)) = (svc.port, svc.bin.parent()) else {
        return Vec::new();
    };
    let Some(main) = main_dir
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
    else {
        return Vec::new();
    };
    let php_root = main_dir.parent().unwrap_or(main_dir);
    let pinned: Vec<String> = pinned
        .iter()
        .filter(|f| has_cgi(&php_root.join(f).join("php-cgi.exe")))
        .cloned()
        .collect();
    plan(base, processes, &main, &pinned)
}

/// Turns a resolved `php-fcgi` service into a pool (see [`members`]); the extra ports become
/// `extra_ports`, so the port pre-check and "who owns this port" cover them.
pub fn configure(
    svc: &mut ResolvedService,
    processes: u32,
    max_requests: u32,
    pinned: &[String],
    has_cgi: &dyn Fn(&Path) -> bool,
) {
    let upstreams = plan_for(svc, processes, pinned, has_cgi);
    let (Some(base), Some(main_dir)) = (
        svc.port,
        svc.bin.parent().map(|p| p.to_string_lossy().into_owned()),
    ) else {
        return;
    };
    if upstreams.is_empty() {
        return;
    }
    let php_root = Path::new(&main_dir)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    svc.pool = members(
        &upstreams,
        base,
        &main_dir,
        &php_root,
        &svc.args,
        &svc.env,
        max_requests,
    );
    svc.extra_ports = all_ports(&upstreams)
        .into_iter()
        .filter(|p| *p != base)
        .collect();
    svc.env
        .insert("PHP_FCGI_MAX_REQUESTS".into(), max_requests.to_string());
}

/// Pilotlight's Nginx file with one `upstream` per entry (pure). `max_fails=0`: a process that is
/// restarting (after its request count) is skipped for that request, never marked down.
pub fn render_upstreams(marker: &str, upstreams: &[Upstream]) -> String {
    let mut out = format!("{marker}\r\n# PHP processes started by Pilotlight's php-fcgi service (Settings on the PHP page).\r\n");
    for u in upstreams {
        out += &format!("\r\nupstream {} {{\r\n", u.name);
        for p in &u.ports {
            out += &format!("    server 127.0.0.1:{p} max_fails=0;\r\n");
        }
        out += "}\r\n";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_skip_xdebug_and_pinned_versions_get_their_own() {
        let u = plan(
            9001,
            4,
            "php-8.4",
            &["php-8.3".into(), "php-8.4".into(), "php-8.3".into()],
        );
        assert_eq!(u.len(), 3);
        assert_eq!(
            (u[0].name.as_str(), u[0].ports.clone()),
            (MAIN_UPSTREAM, vec![9001, 9002, 9004, 9005])
        );
        assert_eq!(
            (u[1].name.as_str(), u[1].ports.clone(), u[1].alias),
            (
                "pilotlight_php_php_8_3",
                vec![9006, 9007, 9008, 9009],
                false
            )
        );
        assert!(
            u[2].alias && u[2].ports == u[0].ports,
            "a pin to the stack's PHP shares its processes"
        );
        assert_eq!(all_ports(&u).len(), 8);
        assert_eq!(upstream_for(&u, Some("php-8.3")), "pilotlight_php_php_8_3");
        assert_eq!(upstream_for(&u, Some("php-8.4")), "pilotlight_php_php_8_4");
        assert_eq!(upstream_for(&u, Some("gone")), MAIN_UPSTREAM);
        assert_eq!(upstream_for(&u, None), MAIN_UPSTREAM);
        assert_eq!(
            plan(9001, 0, "x", &[])[0].ports,
            [9001],
            "clamped to at least one"
        );
        assert_eq!(
            plan(9001, 99, "x", &[])[0].ports.len(),
            MAX_PROCESSES as usize
        );
    }

    #[test]
    fn members_swap_port_folder_and_request_limit() {
        let main = "C:/s/bin/php/php-8.4";
        let u = plan(9001, 2, "php-8.4", &["php-8.3".into()]);
        let args = vec!["-b".to_string(), "127.0.0.1:9001".to_string()];
        let env = BTreeMap::from([
            ("PHPRC".to_string(), main.to_string()),
            ("PHP_FCGI_MAX_REQUESTS".to_string(), "0".to_string()),
        ]);
        let m = members(&u, 9001, main, "C:/s/bin/php", &args, &env, 500);
        assert_eq!(
            m.iter().map(|m| m.port).collect::<Vec<_>>(),
            [9001, 9002, 9004, 9005]
        );
        assert_eq!(m[1].args, ["-b", "127.0.0.1:9002"]);
        assert_eq!(m[0].bin, Path::new(main).join("php-cgi.exe"));
        assert_eq!(
            m[2].bin,
            Path::new("C:/s/bin/php/php-8.3").join("php-cgi.exe")
        );
        assert_eq!(m[2].env["PHPRC"], "C:/s/bin/php/php-8.3");
        assert_eq!(m[2].cwd, Path::new("C:/s/bin/php/php-8.3"));
        assert_eq!(m[3].args, ["-b", "127.0.0.1:9005"]);
        let limits: Vec<&str> = m
            .iter()
            .map(|m| m.env["PHP_FCGI_MAX_REQUESTS"].as_str())
            .collect();
        assert_eq!(
            limits,
            ["500", "501", "500", "501"],
            "staggered per upstream"
        );
        let unlimited = members(&u, 9001, main, "C:/s/bin/php", &args, &env, 0);
        assert!(unlimited
            .iter()
            .all(|m| m.env["PHP_FCGI_MAX_REQUESTS"] == "0"));
    }

    #[test]
    fn upstream_file() {
        let u = plan(9001, 2, "a", &["b".into()]);
        let t = render_upstreams("# MARK", &u);
        assert!(t.starts_with("# MARK\r\n"));
        assert!(t.contains("upstream pilotlight_php {\r\n    server 127.0.0.1:9001 max_fails=0;\r\n    server 127.0.0.1:9002 max_fails=0;\r\n}"));
        assert!(t.contains("upstream pilotlight_php_b {\r\n    server 127.0.0.1:9004 max_fails=0;"));
    }
}
