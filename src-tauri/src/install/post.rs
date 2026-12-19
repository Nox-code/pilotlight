//! What happens after a tool is unpacked: the config it needs to work in this stack. The text
//! edits are pure functions; the `setup_*` functions do the IO and return notes and warnings
//! rather than failing the install over something optional.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::util::fs::{backup_file, write_atomic};
use crate::util::win::CREATE_NO_WINDOW;

/// What a setup step produced.
#[derive(Debug, Default)]
pub struct Outcome {
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
}

fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Runs `exe args` without a window and returns `(exit code, first line of output)`.
pub fn probe(exe: &Path, args: &[&str], timeout: Duration) -> Option<(i32, String)> {
    let mut cmd = Command::new(exe);
    cmd.args(args).creation_flags(CREATE_NO_WINDOW);
    if let Some(d) = exe.parent() {
        cmd.current_dir(d);
    }
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut first = None;
    let out = crate::util::stream::run(&mut cmd, timeout, &cancel, &mut |l| {
        if first.is_none() && !l.trim().is_empty() {
            first = Some(l);
        }
    })
    .ok()?;
    Some((out.code.unwrap_or(-1), first.unwrap_or_default()))
}

/// 0xC0000135 (DLL not found): typically the Visual C++ runtime is missing or too old.
const STATUS_DLL_NOT_FOUND: i32 = 0xC000_0135_u32 as i32;
const STATUS_ENTRYPOINT_NOT_FOUND: i32 = 0xC000_0139_u32 as i32;

fn runtime_hint(code: i32) -> Option<&'static str> {
    (code == STATUS_DLL_NOT_FOUND || code == STATUS_ENTRYPOINT_NOT_FOUND || code == -1073741701)
        .then_some("It could not load a DLL: install or update the Microsoft Visual C++ Redistributable (the Setup page has a button).")
}

// ---- PHP ----------------------------------------------------------------------------------

/// php.ini changes for a dev stack (pure): mail goes to Mailpit, and HTTPS from PHP (curl,
/// streams) uses `cacert` when given.
pub fn php_ini_tweaks(ini: &str, cacert: Option<&str>) -> String {
    use crate::util::ini::set;
    let mut s = set(ini, "mail function", "SMTP", "127.0.0.1");
    s = set(&s, "mail function", "smtp_port", "1025");
    if let Some(c) = cacert {
        let c = format!("\"{}\"", c.replace('\\', "/"));
        s = set(&s, "curl", "curl.cainfo", &c);
        s = set(&s, "openssl", "openssl.cafile", &c);
    }
    s
}

pub const CACERT_URL: &str = "https://curl.se/ca/cacert.pem";
pub const CACERT_SHA_URL: &str = "https://curl.se/ca/cacert.pem.sha256";

/// `{root}\etc\ssl\cacert.pem`: the CA bundle PHP uses for HTTPS (Windows PHP ships none).
pub fn cacert_path(root: &Path) -> PathBuf {
    root.join("etc").join("ssl").join("cacert.pem")
}

/// php.ini from php.ini-development with the default extensions, Mailpit and the CA bundle;
/// then `php -v` to prove it runs.
pub fn setup_php(dir: &Path, cacert: Option<&Path>) -> Outcome {
    let mut o = Outcome::default();
    let ini = crate::php::ini::ini_path(dir);
    if !ini.exists() {
        match crate::php::ini::create(dir, "development") {
            Ok(()) => o.notes.push(
                "Created php.ini from php.ini-development with the usual Laravel extensions on."
                    .into(),
            ),
            Err(e) => o.warnings.push(format!("Could not create php.ini: {e}")),
        }
    }
    if let Ok(text) = std::fs::read_to_string(&ini) {
        let new = php_ini_tweaks(
            &text,
            cacert.map(|c| c.to_string_lossy().into_owned()).as_deref(),
        );
        if new != text {
            match write_atomic(&ini, new.as_bytes()) {
                Ok(()) => o.notes.push(if cacert.is_some() { "php.ini sends mail to Mailpit (port 1025) and uses the CA bundle for HTTPS." } else { "php.ini sends mail to Mailpit (port 1025)." }.into()),
                Err(e) => o.warnings.push(format!("Could not update php.ini: {e}")),
            }
        }
    }
    match probe(&dir.join("php.exe"), &["-v"], Duration::from_secs(20)) {
        Some((0, line)) => o.notes.push(format!("Runs: {line}")),
        Some((code, line)) => o.warnings.push(format!(
            "php -v failed (exit {code}) {line}. {}",
            runtime_hint(code).unwrap_or("")
        )),
        None => o.warnings.push("Could not run php.exe.".into()),
    }
    o
}

// ---- Apache -------------------------------------------------------------------------------

fn uncomment(line: &str) -> Option<String> {
    let t = line.trim_start();
    t.strip_prefix('#').map(|r| r.trim_start().to_string())
}

/// httpd.conf for this stack (pure). Apache Lounge's stock file points at `c:/Apache24` and
/// serves `htdocs`; this points it at its own folder, serves `www` with .htaccess allowed,
/// turns on mod_rewrite, names the server and adds index.php. With `laragon` (the Laragon root,
/// forward slashes) it also includes Laragon's shared config like Laragon's own httpd.conf.
pub fn configure_httpd(conf: &str, srvroot: &str, www: &str, laragon: Option<&str>) -> String {
    let eol = if conf.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = Vec::new();
    let mut in_www_dir = false;
    let mut have_server_name = conf.lines().any(|l| {
        l.trim_start()
            .to_ascii_lowercase()
            .starts_with("servername ")
    });
    for line in conf.lines() {
        let t = line.trim_start();
        let lower = t.to_ascii_lowercase();
        let mut l = line.to_string();
        if lower.starts_with("define srvroot ") {
            l = format!("Define SRVROOT \"{srvroot}\"");
        } else if lower.starts_with("documentroot ") {
            l = format!("DocumentRoot \"{www}\"");
        } else if lower.starts_with("<directory ") && lower.contains("/htdocs\"") {
            l = format!("<Directory \"{www}\">");
            in_www_dir = true;
        } else if in_www_dir && lower.starts_with("allowoverride none") {
            l = line.replacen("None", "All", 1).replacen("none", "All", 1);
        } else if in_www_dir && lower.starts_with("</directory>") {
            in_www_dir = false;
        } else if lower.starts_with("directoryindex ") && !lower.contains("index.php") {
            l = line.replacen("DirectoryIndex", "DirectoryIndex index.php", 1);
        } else if let Some(u) = uncomment(line) {
            let ul = u.to_ascii_lowercase();
            let wanted = [
                "loadmodule rewrite_module ",
                "loadmodule ssl_module ",
                "loadmodule socache_shmcb_module ",
            ];
            if wanted.iter().any(|w| ul.starts_with(w)) {
                l = u;
            } else if !have_server_name && ul.starts_with("servername ") {
                l = "ServerName localhost".into();
                have_server_name = true;
            }
        }
        out.push(l);
    }
    let mut s = out.join(eol);
    s.push_str(eol);
    if let Some(r) = laragon {
        let block = [
            "# Added by Pilotlight: Laragon's shared Apache config".to_string(),
            format!("IncludeOptional \"{r}/etc/apache2/alias/*.conf\""),
            // before the vhosts: a site pinned to its own PHP uses <IfModule fcgid_module>
            format!("Include \"{r}/etc/apache2/fcgid.conf\""),
            format!("IncludeOptional \"{r}/etc/apache2/sites-enabled/*.conf\""),
        ];
        if !s.contains("etc/apache2/fcgid.conf") {
            s.push_str(eol);
            s.push_str(&block.join(eol));
            s.push_str(eol);
        }
    }
    s
}

/// Rewrites httpd.conf, copies mod_fcgid where the stack loads it from, and checks the config.
pub fn setup_apache(
    dir: &Path,
    root: &Path,
    www: &Path,
    laragon: bool,
    fcgid_so: Option<&Path>,
    backups: &Path,
) -> Outcome {
    let mut o = Outcome::default();
    let conf = dir.join("conf").join("httpd.conf");
    match std::fs::read_to_string(&conf) {
        Ok(text) => {
            let lroot = laragon.then(|| fwd(root));
            let new = configure_httpd(&text, &fwd(dir), &fwd(www), lroot.as_deref());
            let _ = backup_file(&conf, backups);
            match write_atomic(&conf, new.as_bytes()) {
                Ok(()) => o.notes.push(format!(
                    "httpd.conf serves {} with .htaccess and mod_rewrite on.",
                    www.display()
                )),
                Err(e) => o.warnings.push(format!("Could not write httpd.conf: {e}")),
            }
        }
        Err(e) => o
            .warnings
            .push(format!("Could not read {}: {e}", conf.display())),
    }
    if let Some(so) = fcgid_so {
        // standalone loads it from etc\pilotlight\modules; Laragon's fcgid.conf names its own copy,
        // so the new Apache also gets one in its modules folder
        let targets = [
            root.join("etc")
                .join("pilotlight")
                .join("modules")
                .join("mod_fcgid.so"),
            dir.join("modules").join("mod_fcgid.so"),
        ];
        for t in targets {
            if let Some(d) = t.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if !t.exists() {
                if let Err(e) = std::fs::copy(so, &t) {
                    o.warnings.push(format!(
                        "Could not copy mod_fcgid.so to {}: {e}",
                        t.display()
                    ));
                }
            }
        }
    }
    let _ = std::fs::create_dir_all(www);
    let _ = std::fs::create_dir_all(dir.join("logs"));
    match probe(
        &dir.join("bin").join("httpd.exe"),
        &["-v"],
        Duration::from_secs(20),
    ) {
        Some((0, line)) => o.notes.push(format!("Runs: {line}")),
        Some((code, line)) => o.warnings.push(format!(
            "httpd -v failed (exit {code}) {line}. {}",
            runtime_hint(code).unwrap_or("")
        )),
        None => o.warnings.push("Could not run httpd.exe.".into()),
    }
    o
}

// ---- Nginx --------------------------------------------------------------------------------

/// Replaces the stock nginx.conf (a sample server for `html\`) with Pilotlight's, which includes
/// Pilotlight's site folder, then checks the config with `nginx -t`.
pub fn setup_nginx(dir: &Path, root: &Path, backups: &Path) -> Outcome {
    let mut o = Outcome::default();
    let conf = dir.join("conf").join("nginx.conf");
    if conf.is_file() {
        let _ = backup_file(&conf, backups);
    }
    match write_atomic(
        &conf,
        crate::sites::nginx::render_main_config(root).as_bytes(),
    ) {
        Ok(()) => o
            .notes
            .push("nginx.conf loads the server blocks Pilotlight writes for your sites.".into()),
        Err(e) => o.warnings.push(format!("Could not write nginx.conf: {e}")),
    }
    let _ = std::fs::create_dir_all(crate::sites::nginx::conf_dir(root));
    for d in ["logs", "temp"] {
        let _ = std::fs::create_dir_all(dir.join(d));
    }
    let prefix = format!("{}/", fwd(dir));
    match probe(
        &dir.join("nginx.exe"),
        &["-t", "-p", &prefix],
        Duration::from_secs(20),
    ) {
        Some((0, _)) => o.notes.push("nginx -t: the configuration is valid.".into()),
        Some((code, line)) => o
            .warnings
            .push(format!("nginx -t failed (exit {code}): {line}")),
        None => o.warnings.push("Could not run nginx.exe.".into()),
    }
    o.notes.push(
        "Switch the Sites page to Nginx to use it; Apache and Nginx both want port 80.".into(),
    );
    o
}

// ---- MySQL / MariaDB ----------------------------------------------------------------------

/// my.ini for a fresh server (pure). Paths with forward slashes.
pub fn render_my_ini(basedir: &str, datadir: &str, port: u16) -> String {
    format!(
        "# Written by Pilotlight\r\n[client]\r\nport={port}\r\n\r\n[mysqld]\r\nport={port}\r\nbind-address=127.0.0.1\r\nbasedir=\"{basedir}\"\r\ndatadir=\"{datadir}\"\r\ncharacter-set-server=utf8mb4\r\ncollation-server=utf8mb4_unicode_ci\r\nmax_allowed_packet=64M\r\n"
    )
}

/// Data folder for a new server: `data\mysql-8` (what Pilotlight's MySQL manifest reads its log
/// from) when free, otherwise one named after the version, so an existing folder is never
/// touched. MariaDB always gets its own.
pub fn pick_datadir(data: &Path, mariadb: bool, version: &str) -> PathBuf {
    let minor: String = version.split('.').take(2).collect::<Vec<_>>().join(".");
    if !mariadb {
        let default = data.join("mysql-8");
        if !default.exists() && version.starts_with("8.") {
            return default;
        }
        return data.join(format!("mysql-{minor}"));
    }
    data.join(format!("mariadb-{minor}"))
}

fn dir_has_files(d: &Path) -> bool {
    std::fs::read_dir(d)
        .map(|mut r| r.next().is_some())
        .unwrap_or(false)
}

/// Writes my.ini and initialises an empty data folder (root with no password). Never runs on
/// a data folder that already has files.
pub fn setup_db(
    dir: &Path,
    data_root: &Path,
    mariadb: bool,
    version: &str,
    emit: &mut dyn FnMut(String),
) -> Outcome {
    let mut o = Outcome::default();
    let datadir = pick_datadir(data_root, mariadb, version);
    let my_ini = dir.join("my.ini");
    if !my_ini.exists() {
        if let Err(e) = write_atomic(
            &my_ini,
            render_my_ini(&fwd(dir), &fwd(&datadir), 3306).as_bytes(),
        ) {
            o.warnings.push(format!("Could not write my.ini: {e}"));
            return o;
        }
    }
    if dir_has_files(&datadir) {
        o.warnings.push(format!("{} already has data, so it was left alone. Point my.ini somewhere else if this server should start empty.", datadir.display()));
        return o;
    }
    let _ = std::fs::create_dir_all(data_root);
    let bin = dir.join("bin");
    let mut cmd = if mariadb {
        let exe = ["mariadb-install-db.exe", "mysql_install_db.exe"]
            .iter()
            .map(|e| bin.join(e))
            .find(|p| p.is_file());
        let Some(exe) = exe else {
            o.warnings.push(
                "mariadb-install-db.exe is missing, so the data folder was not created.".into(),
            );
            return o;
        };
        let mut c = Command::new(exe);
        c.arg(format!("--datadir={}", datadir.display()));
        c
    } else {
        let mut c = Command::new(bin.join("mysqld.exe"));
        c.arg(format!("--defaults-file={}", my_ini.display()))
            .args(["--initialize-insecure", "--console"]);
        c
    };
    cmd.current_dir(dir);
    let cancel = std::sync::atomic::AtomicBool::new(false);
    match crate::util::stream::run(&mut cmd, Duration::from_secs(600), &cancel, &mut |l| {
        emit(l)
    }) {
        Ok(out) if out.success() => {
            o.notes.push(format!(
                "Created the data folder {} (user root, no password).",
                datadir.display()
            ));
            if !mariadb && !datadir.ends_with("mysql-8") {
                o.warnings.push(format!(
                    "The MySQL error log is in {}, not data\\mysql-8; the Logs page reads data\\mysql-8 (change the path in services\\mysql.toml).",
                    datadir.display()
                ));
            }
            if mariadb {
                o.notes
                    .push("MariaDB shows up as a MySQL version: pick it on the MySQL card.".into());
            }
        }
        Ok(out) => {
            let hint = out.code.and_then(runtime_hint).unwrap_or("");
            o.warnings.push(format!(
                "Initialising the data folder failed (exit {:?}). {hint}",
                out.code
            ));
            if !dir_has_files(&datadir) {
                let _ = std::fs::remove_dir_all(&datadir);
            }
        }
        Err(e) => o
            .warnings
            .push(format!("Could not run the initialiser: {e}")),
    }
    o
}

// ---- PostgreSQL ---------------------------------------------------------------------------

/// The port Pilotlight's PostgreSQL listens on.
pub const PG_PORT: u16 = 5432;
/// The superuser `initdb` creates (EDB's and Laragon's name).
pub const PG_SUPERUSER: &str = "postgres";
/// The file in the version folder PostgreSQL starts with (`postgres --config-file`).
pub const PG_CONF: &str = "postgresql.conf";

/// Data folder for a new server: `data\postgresql-<major>`, or `-<major>.<minor>` when that
/// one already exists, so an existing folder is never touched (pure).
pub fn pick_pg_datadir(data: &Path, version: &str) -> PathBuf {
    let major = version.split('.').next().unwrap_or(version);
    let default = data.join(format!("postgresql-{major}"));
    if !default.exists() {
        return default;
    }
    data.join(format!("postgresql-{version}"))
}

/// The config file in the version folder (pure). It reads the data folder's own
/// postgresql.conf first, then pins what Pilotlight relies on: where the data is, this computer
/// only, the port, and the log on the console (Pilotlight's console log). Every file the data folder
/// holds is named, since nothing else tells PostgreSQL where they are: `pg_hosts.conf` from 19
/// on (older versions refuse that setting).
pub fn render_pg_conf(datadir: &str, port: u16, major: u32) -> String {
    let hosts = if major >= 19 {
        format!("hosts_file = '{datadir}/pg_hosts.conf'\r\n")
    } else {
        String::new()
    };
    format!(
        "# Written by Pilotlight. PostgreSQL starts with this file (postgres --config-file=...).\r\n\
# Settings in the data folder's postgresql.conf apply, except the ones set again below.\r\n\
data_directory = '{datadir}'\r\n\
hba_file = '{datadir}/pg_hba.conf'\r\n\
ident_file = '{datadir}/pg_ident.conf'\r\n\
{hosts}\
include_if_exists = '{datadir}/postgresql.conf'\r\n\
\r\n\
listen_addresses = 'localhost'\r\n\
port = {port}\r\n\
logging_collector = off\r\n"
    )
}

/// The data folder a Pilotlight-written config points at (pure).
pub fn pg_conf_datadir(conf: &str) -> Option<String> {
    conf.lines().find_map(|l| {
        let (k, v) = l.split('#').next()?.split_once('=')?;
        (k.trim() == "data_directory")
            .then(|| v.trim().trim_matches('\'').to_string())
            .filter(|v| !v.is_empty())
    })
}

/// initdb's arguments (pure): UTF-8, the `postgres` superuser with no password from this PC
/// (like MySQL's root; the server only listens on localhost). From PostgreSQL 17 the built-in
/// C.UTF-8 locale (Unicode-aware upper/lower, no dependency on a Windows locale); older ones,
/// or when that fails, plain C.
pub fn initdb_args(datadir: &str, major: u32, builtin_locale: bool) -> Vec<String> {
    let mut a = vec![
        "-D".to_string(),
        datadir.to_string(),
        "-U".into(),
        PG_SUPERUSER.into(),
        "-A".into(),
        "trust".into(),
        "-E".into(),
        "UTF8".into(),
    ];
    if builtin_locale && major >= 17 {
        a.extend([
            "--locale=C".into(),
            "--locale-provider=builtin".into(),
            "--builtin-locale=C.UTF-8".into(),
        ]);
    } else {
        a.push("--no-locale".into());
    }
    a
}

/// Writes the version folder's postgresql.conf and creates an empty data folder with initdb.
/// Never runs initdb on a data folder that already has files.
pub fn setup_postgres(
    dir: &Path,
    data_root: &Path,
    version: &str,
    emit: &mut dyn FnMut(String),
) -> Outcome {
    let mut o = Outcome::default();
    let conf = dir.join(PG_CONF);
    let major: u32 = version
        .split('.')
        .next()
        .and_then(|m| m.parse().ok())
        .unwrap_or(0);
    let datadir = match std::fs::read_to_string(&conf)
        .ok()
        .as_deref()
        .and_then(pg_conf_datadir)
    {
        Some(d) => PathBuf::from(d),
        None => {
            let d = pick_pg_datadir(data_root, version);
            if let Err(e) = write_atomic(&conf, render_pg_conf(&fwd(&d), PG_PORT, major).as_bytes())
            {
                o.warnings
                    .push(format!("Could not write {}: {e}", conf.display()));
                return o;
            }
            d
        }
    };
    if dir_has_files(&datadir) {
        o.warnings.push(format!(
            "{} already has data, so it was left alone.",
            datadir.display()
        ));
        return o;
    }
    let _ = std::fs::create_dir_all(data_root);
    let initdb = dir.join("bin").join("initdb.exe");
    if !initdb.is_file() {
        o.warnings
            .push("initdb.exe is missing, so the data folder was not created.".into());
        return o;
    }
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut last = None;
    for builtin in [true, false] {
        if !builtin && major < 17 {
            break;
        }
        let mut cmd = Command::new(&initdb);
        cmd.args(initdb_args(&fwd(&datadir), major, builtin))
            .current_dir(dir);
        last = Some(crate::util::stream::run(
            &mut cmd,
            Duration::from_secs(600),
            &cancel,
            &mut |l| emit(l),
        ));
        match &last {
            Some(Ok(out)) if out.success() => break,
            // initdb removes a data folder it created when it fails; make sure before trying again
            _ if !dir_has_files(&datadir) => {
                let _ = std::fs::remove_dir_all(&datadir);
            }
            _ => break,
        }
    }
    match last {
        Some(Ok(out)) if out.success() => {
            o.notes.push(format!(
                "Created the data folder {} (user {PG_SUPERUSER}, no password, this PC only).",
                datadir.display()
            ));
            o.notes.push(format!(
                "Listens on localhost:{PG_PORT}. Its settings are in {}.",
                conf.display()
            ));
        }
        Some(Ok(out)) => {
            let hint = out.code.and_then(runtime_hint).unwrap_or("");
            o.warnings.push(format!(
                "initdb failed (exit {:?}); its output is above. {hint}",
                out.code
            ));
        }
        Some(Err(e)) => o.warnings.push(format!("Could not run initdb: {e}")),
        None => {}
    }
    match probe(
        &dir.join("bin").join("postgres.exe"),
        &["--version"],
        Duration::from_secs(20),
    ) {
        Some((0, line)) => o.notes.push(format!("Runs: {line}")),
        Some((code, line)) => o.warnings.push(format!(
            "postgres --version failed (exit {code}) {line}. {}",
            runtime_hint(code).unwrap_or("")
        )),
        None => o.warnings.push("Could not run postgres.exe.".into()),
    }
    o
}

// ---- Composer -----------------------------------------------------------------------------

pub const COMPOSER_BAT: &str = "@echo off\r\nphp \"%~dp0composer.phar\" %*\r\n";

pub fn setup_composer(dir: &Path) -> Outcome {
    let mut o = Outcome::default();
    let bat = dir.join("composer.bat");
    if !bat.exists() {
        match std::fs::write(&bat, COMPOSER_BAT) {
            Ok(()) => o.notes.push(
                "Added composer.bat so `composer` works in a terminal (with PHP on PATH).".into(),
            ),
            Err(e) => o
                .warnings
                .push(format!("Could not write composer.bat: {e}")),
        }
    }
    o
}

// ---- Node ---------------------------------------------------------------------------------

pub fn setup_node(dir: &Path) -> Outcome {
    let mut o = Outcome::default();
    match probe(&dir.join("node.exe"), &["-v"], Duration::from_secs(20)) {
        Some((0, line)) => o.notes.push(format!("Runs: node {line}")),
        Some((code, line)) => o
            .warnings
            .push(format!("node -v failed (exit {code}) {line}")),
        None => o.warnings.push("Could not run node.exe.".into()),
    }
    o
}

// ---- Redis / Memcached --------------------------------------------------------------------

/// The config the Redis manifest starts it with (Laragon's file name). Only this computer can
/// connect; the log goes to stdout, so Pilotlight's console log is the log; data (dump.rdb) stays in
/// the version folder.
pub const REDIS_CONF: &str = "# Written by Pilotlight: Redis for local development. Edit freely; Pilotlight does not rewrite it.\r\n\
# The full list of settings, with their defaults, is in redis.conf next to this file.\r\n\
bind 127.0.0.1 -::1\r\n\
protected-mode yes\r\n\
port 6379\r\n\
logfile \"\"\r\n\
dir ./\r\n";

pub fn setup_redis(dir: &Path) -> Outcome {
    let mut o = Outcome::default();
    let conf = dir.join("redis.windows.conf");
    if !conf.exists() {
        match write_atomic(&conf, REDIS_CONF.as_bytes()) {
            Ok(()) => o
                .notes
                .push("Wrote redis.windows.conf: listens on 127.0.0.1:6379 only.".into()),
            Err(e) => o.warnings.push(format!(
                "Could not write redis.windows.conf, so Redis will not start: {e}"
            )),
        }
    }
    match probe(
        &dir.join("redis-server.exe"),
        &["--version"],
        Duration::from_secs(20),
    ) {
        Some((0, line)) => o.notes.push(format!("Runs: {line}")),
        Some((code, line)) => o.warnings.push(format!(
            "redis-server --version failed (exit {code}) {line}"
        )),
        None => o.warnings.push("Could not run redis-server.exe.".into()),
    }
    o
}

pub fn setup_memcached(dir: &Path) -> Outcome {
    let mut o = Outcome::default();
    match probe(&dir.join("memcached.exe"), &["-V"], Duration::from_secs(20)) {
        Some((0, line)) => o.notes.push(format!("Runs: {line}")),
        Some((code, line)) => o
            .warnings
            .push(format!("memcached -V failed (exit {code}) {line}")),
        None => o.warnings.push("Could not run memcached.exe.".into()),
    }
    o
}

/// Pilotlight's `index.php` for Adminer: local only, logs in to Pilotlight's own servers from the
/// Databases page's links, then includes `adminer.php`.
pub const ADMINER_INDEX: &str = include_str!("../../defaults/adminer-index.php");

/// Writes [`ADMINER_INDEX`] next to `adminer.php` (an edited copy is backed up first).
pub fn setup_adminer(dir: &Path, backups: &Path) -> Outcome {
    let mut o = Outcome::default();
    let index = dir.join("index.php");
    if let Ok(old) = std::fs::read_to_string(&index) {
        if old == ADMINER_INDEX {
            return o;
        }
        match crate::util::fs::backup_file(&index, backups) {
            Ok(b) => o
                .notes
                .push(format!("Backed up the old index.php to {}", b.display())),
            Err(e) => {
                o.warnings.push(format!(
                    "Could not back up {}, so it was left alone: {e}",
                    index.display()
                ));
                return o;
            }
        }
    }
    match crate::util::fs::write_atomic(&index, ADMINER_INDEX.as_bytes()) {
        Ok(()) => o.notes.push("Wrote Pilotlight's index.php: Adminer answers this PC only and logs in to Pilotlight's servers from the Databases page.".into()),
        Err(e) => o.warnings.push(format!("Could not write {}: {e}", index.display())),
    }
    o
}

/// `enabled = false` -> `enabled = true` in a manifest's text, keeping everything else (pure).
/// `None` when there is nothing to change.
pub fn turn_on(manifest: &str) -> Option<String> {
    let mut changed = false;
    let out: String = manifest
        .split_inclusive('\n')
        .map(|l| {
            let body = l.trim_end_matches(['\r', '\n']);
            if !changed && body.split('#').next().unwrap_or("").replace(' ', "") == "enabled=false"
            {
                changed = true;
                l.replacen("false", "true", 1)
            } else {
                l.to_string()
            }
        })
        .collect();
    changed.then_some(out)
}

/// Turns a service on in its manifest file (backup first). `Ok(false)` when it already was.
pub fn enable_service(manifest: &Path, backups: &Path) -> std::io::Result<bool> {
    let text = std::fs::read_to_string(manifest)?;
    let Some(new) = turn_on(&text) else {
        return Ok(false);
    };
    backup_file(manifest, backups)?;
    write_atomic(manifest, new.as_bytes())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_is_turned_on_once() {
        let m = "name = \"redis\"\r\n# enabled = false is the default\r\nenabled = false\r\norder = 40\r\n";
        let on = turn_on(m).unwrap();
        assert_eq!(on, "name = \"redis\"\r\n# enabled = false is the default\r\nenabled = true\r\norder = 40\r\n");
        assert!(turn_on(&on).is_none());
        assert!(
            turn_on("name = \"x\"\n").is_none(),
            "no line: the default (on) applies"
        );
        assert_eq!(
            turn_on("enabled=false # off\n").unwrap(),
            "enabled=true # off\n"
        );
    }

    #[test]
    fn redis_conf_is_local_only() {
        assert!(
            REDIS_CONF.contains("bind 127.0.0.1")
                && REDIS_CONF.contains("protected-mode yes")
                && REDIS_CONF.contains("port 6379")
        );
    }

    const STOCK: &str = "Define SRVROOT \"c:/Apache24\"\r\nServerRoot \"${SRVROOT}\"\r\nListen 80\r\n#LoadModule rewrite_module modules/mod_rewrite.so\r\n#LoadModule ssl_module modules/mod_ssl.so\r\n#LoadModule speling_module modules/mod_speling.so\r\n#ServerName www.example.com:80\r\n<Directory />\r\n    AllowOverride none\r\n</Directory>\r\nDocumentRoot \"${SRVROOT}/htdocs\"\r\n<Directory \"${SRVROOT}/htdocs\">\r\n    Options Indexes FollowSymLinks\r\n    AllowOverride None\r\n    Require all granted\r\n</Directory>\r\n<IfModule dir_module>\r\n    DirectoryIndex index.html\r\n</IfModule>\r\n<Directory \"${SRVROOT}/cgi-bin\">\r\n    AllowOverride None\r\n</Directory>\r\n";

    #[test]
    fn httpd_conf_points_at_the_stack() {
        let out = configure_httpd(
            STOCK,
            "C:/pilotlight/bin/apache/httpd-2.4.71",
            "C:/pilotlight/www",
            None,
        );
        assert!(out.contains("Define SRVROOT \"C:/pilotlight/bin/apache/httpd-2.4.71\"\r\n"));
        assert!(
            out.contains("DocumentRoot \"C:/pilotlight/www\"\r\n<Directory \"C:/pilotlight/www\">")
        );
        assert!(out.contains("<Directory \"C:/pilotlight/www\">\r\n    Options Indexes FollowSymLinks\r\n    AllowOverride All\r\n"));
        assert!(
            out.contains("<Directory />\r\n    AllowOverride none\r\n"),
            "root directory stays locked down"
        );
        assert!(
            out.contains("cgi-bin\">\r\n    AllowOverride None\r\n"),
            "only the www block changes"
        );
        assert!(out.contains("\r\nLoadModule rewrite_module modules/mod_rewrite.so\r\n"));
        assert!(out.contains("\r\nLoadModule ssl_module modules/mod_ssl.so\r\n"));
        assert!(out.contains("#LoadModule speling_module"));
        assert!(out.contains("\r\nServerName localhost\r\n"));
        assert!(out.contains("DirectoryIndex index.php index.html"));
        assert!(!out.contains("etc/apache2"));
        // idempotent
        assert_eq!(
            configure_httpd(
                &out,
                "C:/pilotlight/bin/apache/httpd-2.4.71",
                "C:/pilotlight/www",
                None
            ),
            out
        );
    }

    #[test]
    fn httpd_conf_in_laragon_mode_includes_laragon_config_once() {
        let out = configure_httpd(
            STOCK,
            "C:/laragon/bin/apache/h",
            "C:/laragon/www",
            Some("C:/laragon"),
        );
        assert!(out.contains("Include \"C:/laragon/etc/apache2/fcgid.conf\"\r\n"));
        assert!(out.contains("IncludeOptional \"C:/laragon/etc/apache2/sites-enabled/*.conf\""));
        let again = configure_httpd(
            &out,
            "C:/laragon/bin/apache/h",
            "C:/laragon/www",
            Some("C:/laragon"),
        );
        assert_eq!(again.matches("fcgid.conf").count(), 1);
        // mod_fcgid is loaded before the vhosts that use it
        assert!(out.find("fcgid.conf").unwrap() < out.find("sites-enabled").unwrap());
    }

    #[test]
    fn php_ini_mail_and_ca() {
        let ini = "[PHP]\r\nengine=On\r\n[mail function]\r\nSMTP = localhost\r\nsmtp_port = 25\r\n[curl]\r\n;curl.cainfo =\r\n";
        let out = php_ini_tweaks(ini, Some("C:\\pilotlight\\etc\\ssl\\cacert.pem"));
        assert!(out.contains("SMTP =127.0.0.1\r\n"), "{out}");
        assert!(out.contains("smtp_port =1025\r\n"));
        assert!(out.contains("curl.cainfo=\"C:/pilotlight/etc/ssl/cacert.pem\"\r\n"));
        assert!(
            out.contains("[openssl]\r\nopenssl.cafile=\"C:/pilotlight/etc/ssl/cacert.pem\"\r\n")
        );
        assert_eq!(
            php_ini_tweaks(&out, Some("C:\\pilotlight\\etc\\ssl\\cacert.pem")),
            out
        );
    }

    #[test]
    fn postgres_config_and_data_folder() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            pick_pg_datadir(d.path(), "18.7"),
            d.path().join("postgresql-18")
        );
        std::fs::create_dir_all(d.path().join("postgresql-18")).unwrap();
        assert_eq!(
            pick_pg_datadir(d.path(), "18.7"),
            d.path().join("postgresql-18.7")
        );
        let conf = render_pg_conf("C:/k/data/postgresql-18", 5432, 18);
        assert!(!conf.contains("hosts_file"), "PostgreSQL 18 refuses it");
        assert!(render_pg_conf("C:/k/data/postgresql-19", 5432, 19)
            .contains("hosts_file = 'C:/k/data/postgresql-19/pg_hosts.conf'\r\n"));
        assert!(conf.contains("data_directory = 'C:/k/data/postgresql-18'\r\n"));
        assert!(conf.contains("hba_file = 'C:/k/data/postgresql-18/pg_hba.conf'"));
        assert!(
            conf.contains("listen_addresses = 'localhost'")
                && conf.contains("port = 5432")
                && conf.contains("logging_collector = off")
        );
        // the include comes before the pinned settings, so they win
        assert!(conf.find("include_if_exists").unwrap() < conf.find("listen_addresses").unwrap());
        assert_eq!(
            pg_conf_datadir(&conf).as_deref(),
            Some("C:/k/data/postgresql-18")
        );
        assert_eq!(pg_conf_datadir("# data_directory = 'x'\n"), None);
        let a = initdb_args("C:/k/data/pg", 18, true);
        assert!(
            a.windows(2).any(|w| w == ["-U", "postgres"])
                && a.windows(2).any(|w| w == ["-A", "trust"])
        );
        assert!(a.contains(&"--builtin-locale=C.UTF-8".to_string()));
        assert!(
            initdb_args("C:/k/data/pg", 16, true).contains(&"--no-locale".to_string()),
            "no builtin provider before 17"
        );
        assert!(initdb_args("C:/k/data/pg", 18, false).contains(&"--no-locale".to_string()));
    }

    #[test]
    fn datadir_never_reuses_an_existing_one() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            pick_datadir(d.path(), false, "8.4.13"),
            d.path().join("mysql-8")
        );
        std::fs::create_dir_all(d.path().join("mysql-8")).unwrap();
        assert_eq!(
            pick_datadir(d.path(), false, "8.4.13"),
            d.path().join("mysql-8.4")
        );
        assert_eq!(
            pick_datadir(d.path(), true, "11.8.9"),
            d.path().join("mariadb-11.8")
        );
        let ini = render_my_ini("C:/k/bin/mysql/m", "C:/k/data/mysql-8", 3306);
        assert!(
            ini.contains("datadir=\"C:/k/data/mysql-8\"") && ini.contains("[mysqld]\r\nport=3306")
        );
    }
}
