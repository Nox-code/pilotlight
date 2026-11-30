//! Nginx side of Sites (pure text in, text out). Pilotlight keeps every file it writes in
//! `{root}\etc\pilotlight\nginx\` and adds one `include` for that folder to the `http {}` block of
//! Nginx's own config. PHP goes over FastCGI to an `upstream` of the `php-fcgi` service's
//! processes (see `services::php_pool`), written to [`UPSTREAM_FILE`] in the same folder.

use std::path::{Path, PathBuf};

use super::MARKER;

/// Where Pilotlight's Nginx server blocks go (both modes: Laragon leaves its Nginx unconfigured).
pub fn conf_dir(root: &Path) -> PathBuf {
    root.join("etc").join("pilotlight").join("nginx")
}

/// The include argument for Nginx's main config.
pub fn include_glob(root: &Path) -> String {
    format!("{}/*.conf", fwd(&conf_dir(root)))
}

/// The upstreams of the PHP pool.
pub const UPSTREAM_FILE: &str = "00-pilotlight-php.conf";

use crate::services::php_pool::{self, Upstream, MAIN_UPSTREAM};

/// Sorts first, so Nginx picks it as the default server for unknown names.
pub const DEFAULT_FILE: &str = "00-pilotlight-default.conf";

fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The PHP location every server block shares.
fn php_location(fastcgi: &str) -> String {
    format!(
        "    location ~ \\.php$ {{\r\n        fastcgi_split_path_info ^(.+\\.php)(/.+)$;\r\n        try_files $fastcgi_script_name =404;\r\n        fastcgi_pass {fastcgi};\r\n        fastcgi_index index.php;\r\n        include fastcgi_params;\r\n        fastcgi_param SCRIPT_FILENAME $document_root$fastcgi_script_name;\r\n        fastcgi_param PATH_INFO $fastcgi_path_info;\r\n        fastcgi_read_timeout 3600;\r\n    }}\r\n"
    )
}

fn server(
    listen: &str,
    names: &str,
    doc_root: &str,
    front_controller: bool,
    ssl: Option<(&Path, &Path)>,
    fastcgi: &str,
) -> String {
    let fallback = if front_controller {
        "/index.php?$query_string"
    } else {
        "=404"
    };
    let ssl_lines = ssl
        .map(|(c, k)| {
            format!(
                "    ssl_certificate \"{}\";\r\n    ssl_certificate_key \"{}\";\r\n",
                fwd(c),
                fwd(k)
            )
        })
        .unwrap_or_default();
    format!(
        "server {{\r\n    listen {listen};\r\n    server_name {names};\r\n    root \"{doc_root}\";\r\n    index index.php index.html index.htm;\r\n    charset utf-8;\r\n    client_max_body_size 128m;\r\n{ssl_lines}\r\n    location / {{\r\n        try_files $uri $uri/ {fallback};\r\n    }}\r\n\r\n{}\r\n    location ~ /\\.(?!well-known) {{\r\n        deny all;\r\n    }}\r\n}}\r\n",
        php_location(fastcgi)
    )
}

/// One site (pure): `http://<domain>` and its subdomains, with a Laravel-style front
/// controller fallback; plus a 443 block when `ssl` (certificate, key) is given. PHP goes to
/// the `fastcgi` upstream.
pub fn render_site(
    domain: &str,
    doc_root: &Path,
    port: u16,
    ssl: Option<(&Path, &Path)>,
    fastcgi: &str,
) -> String {
    let names = format!("{domain} *.{domain}");
    let root = fwd(doc_root);
    let mut out = format!("{MARKER}\r\n\r\n");
    out += &server(&port.to_string(), &names, &root, true, None, fastcgi);
    if let Some(s) = ssl {
        out += "\r\n";
        out += &server("443 ssl", &names, &root, true, Some(s), fastcgi);
    }
    out
}

/// A tool Pilotlight serves for this PC only, such as Adminer (pure): local addresses only.
pub fn render_tool(domain: &str, doc_root: &Path, port: u16) -> String {
    let block = server(
        &port.to_string(),
        domain,
        &fwd(doc_root),
        false,
        None,
        MAIN_UPSTREAM,
    );
    let local = "    allow 127.0.0.1;\r\n    allow ::1;\r\n    deny all;\r\n";
    format!(
        "{MARKER}\r\n\r\n{}",
        block.replacen(
            "    charset utf-8;\r\n",
            &format!("    charset utf-8;\r\n{local}"),
            1
        )
    )
}

/// The catch-all: unknown names and http://localhost serve the sites folder itself (pure).
pub fn render_default(www: &Path, port: u16) -> String {
    format!(
        "{MARKER}\r\n\r\n{}",
        server(
            &format!("{port} default_server"),
            "localhost _",
            &fwd(www),
            false,
            None,
            MAIN_UPSTREAM
        )
    )
}

/// Everything Pilotlight's Nginx folder should hold (file name -> content). `pinned_of` gives the
/// PHP folder a site is pinned to; it uses that folder's upstream when `upstreams` has one.
/// Without upstreams (no PHP yet) the main one still points at port 9001, so the config loads.
pub fn desired(
    sites: &[super::Found],
    www: &Path,
    port: u16,
    ssl_of: &dyn Fn(&super::Found) -> Option<(PathBuf, PathBuf)>,
    upstreams: &[Upstream],
    pinned_of: &dyn Fn(&super::Found) -> Option<String>,
) -> Vec<(String, String)> {
    let fallback;
    let upstreams = if upstreams.is_empty() {
        fallback = php_pool::plan(9001, 1, "", &[]);
        &fallback[..]
    } else {
        upstreams
    };
    let mut out = vec![
        (DEFAULT_FILE.to_string(), render_default(www, port)),
        (
            UPSTREAM_FILE.to_string(),
            php_pool::render_upstreams(MARKER, upstreams),
        ),
    ];
    for s in sites {
        let ssl = ssl_of(s);
        let r = ssl.as_ref().map(|(c, k)| (c.as_path(), k.as_path()));
        let fastcgi = php_pool::upstream_for(upstreams, pinned_of(s).as_deref());
        out.push((
            super::vhost_file_name(&s.domain),
            render_site(&s.domain, &s.doc_root, port, r, fastcgi),
        ));
    }
    out
}

/// The config Pilotlight writes for an Nginx it installed (pure): no sample server, just the
/// basics and Pilotlight's folder.
pub fn render_main_config(root: &Path) -> String {
    format!(
        "# Written by Pilotlight. Sites live in {dir}; edit those through Pilotlight's Sites page.\r\nworker_processes  1;\r\n\r\nevents {{\r\n    worker_connections  1024;\r\n}}\r\n\r\nhttp {{\r\n    include       mime.types;\r\n    default_type  application/octet-stream;\r\n    sendfile        on;\r\n    keepalive_timeout  65;\r\n    server_names_hash_bucket_size 128;\r\n\r\n    include \"{glob}\";\r\n}}\r\n",
        dir = fwd(&conf_dir(root)),
        glob = include_glob(root)
    )
}

/// Strips a `#` comment that is not inside quotes.
fn code_part(line: &str) -> &str {
    let mut quote = None;
    for (i, c) in line.char_indices() {
        match (c, quote) {
            ('"' | '\'', None) => quote = Some(c),
            (q, Some(open)) if q == open => quote = None,
            ('#', None) => return &line[..i],
            _ => {}
        }
    }
    line
}

/// True when the config already includes `glob` (normalised compare, comments ignored).
pub fn includes(conf: &str, glob: &str) -> bool {
    let want = crate::util::paths::norm(glob);
    conf.lines().map(code_part).any(|l| {
        let t = l.trim().trim_end_matches(';').trim();
        t.strip_prefix("include").is_some_and(|rest| {
            rest.starts_with(char::is_whitespace)
                && crate::util::paths::norm(rest.trim().trim_matches(['"', '\''])) == want
        })
    })
}

/// Adds `include "<glob>";` as the last line of the `http {}` block (pure). `None` when
/// there is no `http` block to add it to.
pub fn add_include(conf: &str, glob: &str) -> Option<String> {
    if includes(conf, glob) {
        return Some(conf.to_string());
    }
    let eol = if conf.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<&str> = conf.split_inclusive('\n').collect();
    // find `http {`, then the line holding its matching `}`
    let mut depth = 0i32;
    let mut in_http = false;
    let mut close_line = None;
    for (i, raw) in lines.iter().enumerate() {
        let code = code_part(raw);
        if !in_http {
            let t = code.trim_start();
            if t.starts_with("http") && t[4..].trim_start().starts_with('{') {
                in_http = true;
                depth = 0;
            } else {
                continue;
            }
        }
        for c in code.chars() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        close_line = Some(i);
                    }
                }
                _ => {}
            }
            if close_line.is_some() {
                break;
            }
        }
        if close_line.is_some() {
            break;
        }
    }
    let at = close_line?;
    let mut out: Vec<String> = lines.iter().map(|s| s.to_string()).collect();
    out.insert(at, format!("    # Added by Pilotlight: its Sites page writes server blocks here{eol}    include \"{glob}\";{eol}"));
    Some(out.concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STOCK: &str = "worker_processes  1;\r\nevents {\r\n    worker_connections  1024;\r\n}\r\nhttp {\r\n    include       mime.types;\r\n    server {\r\n        listen       80;\r\n        location / { # a { in a comment\r\n            root   html;\r\n        }\r\n    }\r\n}\r\n";

    #[test]
    fn include_goes_inside_http_once() {
        let glob = "C:/pilotlight/etc/pilotlight/nginx/*.conf";
        let out = add_include(STOCK, glob).unwrap();
        assert!(out.ends_with("    }\r\n    # Added by Pilotlight: its Sites page writes server blocks here\r\n    include \"C:/pilotlight/etc/pilotlight/nginx/*.conf\";\r\n}\r\n"), "{out}");
        assert!(includes(
            &out,
            "c:\\PILOTLIGHT\\etc\\pilotlight\\nginx\\*.conf"
        ));
        assert_eq!(add_include(&out, glob).unwrap(), out, "idempotent");
        assert!(
            !includes(
                "# include \"C:/pilotlight/etc/pilotlight/nginx/*.conf\";",
                glob
            ),
            "commented out does not count"
        );
        assert_eq!(add_include("events {}\n", glob), None);
    }

    #[test]
    fn server_blocks() {
        let s = render_site(
            "blog.test",
            Path::new("C:\\www\\blog\\public"),
            80,
            None,
            MAIN_UPSTREAM,
        );
        assert!(s.starts_with(MARKER));
        assert!(s.contains("listen 80;\r\n    server_name blog.test *.blog.test;\r\n    root \"C:/www/blog/public\";"));
        assert!(s.contains("try_files $uri $uri/ /index.php?$query_string;"));
        assert!(s.contains("fastcgi_pass pilotlight_php;"));
        assert!(!s.contains("443"));
        let tls = render_site(
            "blog.test",
            Path::new("C:\\www\\blog"),
            8080,
            Some((Path::new("C:\\c\\blog.crt"), Path::new("C:\\c\\blog.key"))),
            "pilotlight_php_x",
        );
        assert!(tls.contains("fastcgi_pass pilotlight_php_x;"));
        assert!(
            tls.contains("listen 8080;")
                && tls.contains("listen 443 ssl;")
                && tls.contains("ssl_certificate \"C:/c/blog.crt\";")
        );
        let d = render_default(Path::new("C:\\www"), 80);
        assert!(
            d.contains("listen 80 default_server;") && d.contains("try_files $uri $uri/ =404;")
        );
        let main = render_main_config(Path::new("C:\\pilotlight"));
        assert!(includes(&main, &include_glob(Path::new("C:\\pilotlight"))));
        assert!(!main.contains("server {"));
    }

    #[test]
    fn pinned_sites_use_their_upstream() {
        let f = |n: &str| crate::sites::Found {
            name: n.into(),
            domain: format!("{n}.test"),
            path: PathBuf::from(format!("C:/www/{n}")),
            doc_root: PathBuf::from(format!("C:/www/{n}")),
            laravel: false,
        };
        let sites = [f("old"), f("new")];
        let ups = php_pool::plan(9001, 2, "php-8.4", &["php-8.3".into()]);
        let pinned = |s: &crate::sites::Found| (s.name == "old").then(|| "php-8.3".to_string());
        let want = desired(&sites, Path::new("C:/www"), 80, &|_| None, &ups, &pinned);
        let get = |name: &str| {
            want.iter()
                .find(|(n, _)| n.contains(name))
                .map(|(_, c)| c.clone())
                .unwrap()
        };
        assert!(get("old.test").contains("fastcgi_pass pilotlight_php_php_8_3;"));
        assert!(get("new.test").contains("fastcgi_pass pilotlight_php;"));
        assert!(get(UPSTREAM_FILE).contains("upstream pilotlight_php_php_8_3 {"));
        // no PHP yet: the main upstream still exists, so Nginx loads its config
        let bare = desired(&sites, Path::new("C:/www"), 80, &|_| None, &[], &|_| None);
        assert!(bare.iter().any(|(n, c)| n == UPSTREAM_FILE
            && c.contains("upstream pilotlight_php {\r\n    server 127.0.0.1:9001 max_fails=0;")));
    }
}
