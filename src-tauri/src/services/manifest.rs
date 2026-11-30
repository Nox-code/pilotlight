//! Service manifests (`services/*.toml`): parsing, validation, placeholder expansion and
//! version resolution.
//!
//! Version precedence for a versioned service:
//! 1. `pilotlight.json` `versions[name]`, if that folder still exists under `versions_dir`
//! 2. the manifest's `version`
//! 3. the newest folder under `versions_dir` (numbers parsed from the name, then lexical)

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::config::{self, AppPaths, PilotlightJson};
use crate::services::template::{expand, Vars};
use crate::types::{HealthKind, LogSource, Mode, ServiceInfo};

fn yes() -> bool {
    true
}
fn default_health() -> HealthKind {
    HealthKind::Process
}
fn default_health_path() -> String {
    "/".into()
}
fn default_start_timeout() -> u64 {
    15_000
}
fn default_stop_timeout() -> u64 {
    10_000
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    pub label: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub order: i32,
    /// Fallback version folder when `pilotlight.json` has no (valid) choice.
    pub version: Option<String>,
    /// Directory whose subfolders are the versions. Default `{root}/bin/<name>`.
    pub versions_dir: Option<String>,
    /// laragon.ini section holding `Version=`; default is `name`.
    pub laragon_section: Option<String>,
    pub bin: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub port: Option<u16>,
    #[serde(default)]
    pub extra_ports: Vec<u16>,
    #[serde(default = "default_health")]
    pub health: HealthKind,
    #[serde(default = "default_health_path")]
    pub health_path: String,
    #[serde(default = "default_start_timeout")]
    pub start_timeout_ms: u64,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub pid_file: Option<String>,
    pub main_config: Option<String>,
    /// Link shown on the service card (http://localhost or 127.0.0.1 only). Defaults to
    /// `http://localhost[:port]` for services with `health = "http"`.
    pub open_url: Option<String>,
    /// Text of that link; default "Open localhost".
    pub open_label: Option<String>,
    pub stop: Option<StopSpec>,
    #[serde(default)]
    pub logs: Vec<LogSpec>,
    #[serde(default)]
    pub php_hooks: Vec<PhpHook>,
}

/// `event = "name"` or `event = ["name", "other"]`.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum EventNames {
    One(String),
    Many(Vec<String>),
}

impl EventNames {
    pub fn names(&self) -> Vec<String> {
        match self {
            EventNames::One(s) => vec![s.clone()],
            EventNames::Many(v) => v.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StopSpec {
    /// A command that asks the service to exit (mysqladmin shutdown, nginx -s quit...).
    pub bin: Option<String>,
    /// Or: a named Win32 event the service waits on, set to ask it to exit. `{pid}` is the
    /// PID Pilotlight launched (MySQL: `mysqld{pid}_shutdown`, MariaDB: `MySQLShutdown{pid}`). A list
    /// means "whichever of these the process created". Exactly one of `bin` / `event`.
    pub event: Option<EventNames>,
    /// `{pid}` in these is the PID Pilotlight launched (PostgreSQL: `pg_ctl kill INT {pid}`).
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_stop_timeout")]
    pub timeout_ms: u64,
    /// Run the stop command only when our job owns the service port. Not checked for `event`
    /// (its name carries the PID Pilotlight launched, so it can only reach our own process).
    #[serde(default = "yes")]
    pub require_port_owner: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogSpec {
    pub id: String,
    pub label: String,
    pub path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HookKind {
    Rewrite,
    Template,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HookOnly {
    Laragon,
    Standalone,
    #[default]
    Always,
}

impl HookOnly {
    /// Whether a hook with this `only` setting runs in `mode`.
    pub fn applies(self, mode: Mode) -> bool {
        match self {
            HookOnly::Always => true,
            HookOnly::Laragon => mode == Mode::Laragon,
            HookOnly::Standalone => mode == Mode::Standalone,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhpHook {
    pub kind: HookKind,
    pub file: Option<String>,
    pub template: Option<String>,
    pub output: Option<String>,
    #[serde(default)]
    pub only: HookOnly,
}

// ---------------------------------------------------------------------------------------------
// resolved form
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopAction {
    Command {
        bin: PathBuf,
        args: Vec<String>,
    },
    /// Event name with `{pid}` still in it (filled in at stop time).
    /// Event name templates; the first one the process created is set.
    Event(Vec<String>),
}

#[derive(Debug, Clone)]
pub struct ResolvedStop {
    pub action: StopAction,
    pub timeout_ms: u64,
    pub require_port_owner: bool,
}

#[derive(Debug, Clone)]
pub struct ResolvedHook {
    pub kind: HookKind,
    pub file: Option<PathBuf>,
    pub template: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub only: HookOnly,
}

/// The services that belong to Nginx (it needs PHP as a FastCGI server; Apache runs PHP itself).
pub const NGINX_SIDE: &[&str] = &["nginx", "php-fcgi"];
pub const WEB_SERVERS: &[&str] = &["apache", "nginx"];

/// The web server choice decides which side is enabled, whatever the manifests say: `nginx`
/// turns Apache off and Nginx + php-fcgi on; anything else does the reverse (pure).
pub fn apply_web_server(entries: &mut [ServiceEntry], choice: &str) {
    let nginx = choice == "nginx";
    for e in entries.iter_mut() {
        let on = match e.info.name.as_str() {
            "apache" => !nginx,
            n if NGINX_SIDE.contains(&n) => nginx,
            _ => continue,
        };
        // a broken manifest of the chosen side stays enabled, so its error card shows
        e.info.enabled = on;
        if let Some(r) = e.resolved.as_mut() {
            r.enabled = on;
        }
    }
}

/// A manifest with every placeholder expanded. Paths keep forward slashes as written.
#[derive(Debug, Clone)]
pub struct ResolvedService {
    pub name: String,
    pub label: String,
    pub enabled: bool,
    pub order: i32,
    pub version: Option<String>,
    pub versions_dir: Option<PathBuf>,
    pub laragon_section: String,
    pub bin: PathBuf,
    pub args: Vec<String>,
    /// Passed verbatim instead of `args` (site processes: `/d /s /c "<command>"`).
    pub raw_args: Option<String>,
    pub cwd: PathBuf,
    pub port: Option<u16>,
    pub extra_ports: Vec<u16>,
    pub health: HealthKind,
    pub health_path: String,
    pub start_timeout_ms: u64,
    pub env: BTreeMap<String, String>,
    pub pid_file: Option<PathBuf>,
    pub main_config: Option<PathBuf>,
    pub stop: Option<ResolvedStop>,
    /// Declared logs plus `<name>:console` (last).
    pub logs: Vec<LogSource>,
    /// Where the supervisor captures stdout/stderr.
    pub console_log: PathBuf,
    /// `{root}/bin/<first component after bin>` when `bin` lives there (used by nuke).
    pub service_dir: Option<PathBuf>,
    pub php_hooks: Vec<ResolvedHook>,
    /// Several processes in one job instead of `bin`/`args` (the PHP pool behind Nginx; see
    /// `php_pool`). Empty for every other service.
    pub pool: Vec<super::php_pool::PoolMember>,
}

#[derive(Debug, Clone)]
pub struct ServiceEntry {
    pub info: ServiceInfo,
    /// `None` when the manifest is broken or could not be resolved (see `info.error`).
    pub resolved: Option<ResolvedService>,
}

// ---------------------------------------------------------------------------------------------
// loading
// ---------------------------------------------------------------------------------------------

#[derive(Debug)]
pub struct Loaded {
    pub path: PathBuf,
    pub stem: String,
    pub manifest: Result<Manifest, String>,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Structural checks serde cannot express.
pub fn validate(m: &Manifest) -> Result<(), String> {
    if !valid_name(&m.name) {
        return Err(format!(
            "invalid name '{}': use lowercase letters, digits and '-'",
            m.name
        ));
    }
    if m.bin.trim().is_empty() {
        return Err("bin must not be empty".into());
    }
    if let Some(s) = &m.stop {
        match (&s.bin, &s.event) {
            (Some(b), None) if !b.trim().is_empty() => {}
            (None, Some(events)) => {
                let names = events.names();
                if names.is_empty() {
                    return Err("stop.event must name at least one event".into());
                }
                for e in &names {
                    let plain = e.replace("{pid}", "");
                    if plain.is_empty()
                        || !plain
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
                    {
                        return Err(format!("invalid stop.event '{e}': use letters, digits, '_', '-', '.' and {{pid}}"));
                    }
                }
                if !s.args.is_empty() {
                    return Err("stop.args only applies to stop.bin".into());
                }
            }
            (Some(_), None) => return Err("stop.bin must not be empty".into()),
            _ => return Err("[stop] needs exactly one of bin or event".into()),
        }
    }
    let mut seen = Vec::new();
    for l in &m.logs {
        if l.id.is_empty() || l.id == "console" || l.id.contains(':') {
            return Err(format!("invalid log id '{}'", l.id));
        }
        if seen.contains(&l.id) {
            return Err(format!("duplicate log id '{}'", l.id));
        }
        seen.push(l.id.clone());
    }
    for (i, h) in m.php_hooks.iter().enumerate() {
        let need = |v: &Option<String>, what: &str| match v {
            Some(s) if !s.trim().is_empty() => Ok(()),
            _ => Err(format!("php_hooks[{i}]: kind {:?} needs '{what}'", h.kind).to_lowercase()),
        };
        match h.kind {
            HookKind::Rewrite => need(&h.file, "file")?,
            HookKind::Template => {
                need(&h.template, "template")?;
                need(&h.output, "output")?;
            }
        }
    }
    Ok(())
}

pub fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let m: Manifest =
        toml::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    validate(&m)?;
    Ok(m)
}

/// Reads every `*.toml` in `dir` (sorted by file name). A bad file yields an `Err` entry and
/// never blocks the others; a repeated name makes the later file an error.
pub fn load_dir(dir: &Path) -> Vec<Loaded> {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .is_some_and(|x| x.eq_ignore_ascii_case("toml"))
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));

    let mut seen: HashMap<String, String> = HashMap::new();
    let mut out = Vec::new();
    for path in files {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file_name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let manifest = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read: {e}"))
            .and_then(|t| parse_manifest(&t))
            .and_then(|m| {
                if let Some(first) = seen.get(&m.name) {
                    return Err(format!(
                        "duplicate service name '{}' (already defined in {first})",
                        m.name
                    ));
                }
                seen.insert(m.name.clone(), file_name.clone());
                Ok(m)
            });
        out.push(Loaded {
            path,
            stem,
            manifest,
        });
    }
    out
}

/// `(pilotlight.json key, laragon.ini section)` pairs to seed: every valid manifest plus `php`.
pub fn seed_pairs(loaded: &[Loaded]) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = loaded
        .iter()
        .filter_map(|l| l.manifest.as_ref().ok())
        .map(|m| {
            (
                m.name.clone(),
                m.laragon_section.clone().unwrap_or_else(|| m.name.clone()),
            )
        })
        .collect();
    pairs.push(("php".into(), "php".into()));
    pairs
}

// ---------------------------------------------------------------------------------------------
// version resolution
// ---------------------------------------------------------------------------------------------

fn version_key(name: &str) -> Vec<u64> {
    let mut nums = Vec::new();
    let mut cur = String::new();
    for c in name.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_digit() {
            cur.push(c);
        } else if !cur.is_empty() {
            nums.push(cur.parse::<u64>().unwrap_or(u64::MAX));
            cur.clear();
        }
    }
    nums
}

/// Newest first: by the numbers in the name, then lexically.
pub fn sort_newest_first(folders: &mut [String]) {
    folders.sort_by(|a, b| version_key(b).cmp(&version_key(a)).then_with(|| b.cmp(a)));
}

/// Applies the precedence documented at the top of this module. `available` must be sorted
/// newest first.
pub fn resolve_version(
    chosen: Option<&str>,
    manifest_version: Option<&str>,
    available: &[String],
) -> Option<String> {
    if let Some(c) = chosen {
        if let Some(found) = available.iter().find(|a| a.eq_ignore_ascii_case(c)) {
            return Some(found.clone());
        }
    }
    if let Some(v) = manifest_version {
        return Some(v.to_string());
    }
    available.first().cloned()
}

/// Subdirectory names of `dir` (empty if it does not exist).
pub fn fs_list_dirs(dir: &Path) -> Vec<String> {
    match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn fwd(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    s.trim_end_matches('/').to_string()
}

/// Everything resolution needs from the outside world.
pub struct LoadCtx<'a> {
    pub root: &'a Path,
    pub home: &'a Path,
    pub logs: &'a Path,
    pub hostname: &'a str,
    /// `pilotlight.json` versions.
    pub versions: &'a BTreeMap<String, String>,
    /// Lists subfolder names of a directory (use [`fs_list_dirs`]; tests inject fakes).
    pub list_dirs: &'a dyn Fn(&Path) -> Vec<String>,
}

impl LoadCtx<'_> {
    fn sorted_dirs(&self, dir: &Path) -> Vec<String> {
        let mut v = (self.list_dirs)(dir);
        sort_newest_first(&mut v);
        v
    }

    /// The PHP version folder: `versions["php"]` if it exists, else the newest.
    pub fn php_folder(&self) -> Option<String> {
        let dirs = self.sorted_dirs(&self.root.join("bin").join("php"));
        resolve_version(self.versions.get("php").map(String::as_str), None, &dirs)
    }

    fn base_vars(&self) -> Vars {
        let root = fwd(self.root);
        let mut v = Vars::new();
        v.insert("root".into(), root.clone());
        v.insert("hostname".into(), self.hostname.to_string());
        v.insert("logs".into(), fwd(self.logs));
        v.insert("home".into(), fwd(self.home));
        v.insert("php_root".into(), format!("{root}/bin/php"));
        if let Some(f) = self.php_folder() {
            v.insert("php_dir".into(), format!("{root}/bin/php/{f}"));
        }
        v
    }
}

fn uses_version(m: &Manifest) -> bool {
    m.bin.contains("{version}")
        || m.cwd.as_deref().is_some_and(|c| c.contains("{version}"))
        || m.args.iter().any(|a| a.contains("{version}"))
}

fn error_entry(
    name: &str,
    label: Option<&str>,
    m: Option<&Manifest>,
    manifest_path: &Path,
    versions: Vec<String>,
    msg: String,
) -> ServiceEntry {
    ServiceEntry {
        info: ServiceInfo {
            name: name.to_string(),
            label: label.unwrap_or(name).to_string(),
            enabled: m.is_some_and(|m| m.enabled),
            order: m.map_or(0, |m| m.order),
            version: None,
            versions,
            bin: None,
            main_config: None,
            open_url: None,
            open_label: None,
            port: m.and_then(|m| m.port),
            extra_ports: m.map(|m| m.extra_ports.clone()).unwrap_or_default(),
            health: m.map_or(HealthKind::Process, |m| m.health),
            logs: Vec::new(),
            manifest_path: manifest_path.to_string_lossy().into_owned(),
            error: Some(msg),
        },
        resolved: None,
    }
}

/// Expands one manifest into a [`ServiceEntry`]; any failure becomes an entry with `error` set.
pub fn build_entry(m: &Manifest, manifest_path: &Path, ctx: &LoadCtx) -> ServiceEntry {
    if ctx.root.as_os_str().is_empty() {
        return error_entry(
            &m.name,
            m.label.as_deref(),
            Some(m),
            manifest_path,
            Vec::new(),
            "root folder is not configured".into(),
        );
    }
    let mut vars = ctx.base_vars();
    if let Some(p) = m.port {
        vars.insert("port".into(), p.to_string());
    }

    let versioned = m.versions_dir.is_some() || m.version.is_some() || uses_version(m);
    let mut available = Vec::new();
    let mut versions_dir = None;
    if versioned {
        let dir_tpl = m
            .versions_dir
            .clone()
            .unwrap_or_else(|| format!("{{root}}/bin/{}", m.name));
        match expand(&dir_tpl, &vars) {
            Ok(d) => {
                available = ctx.sorted_dirs(Path::new(&d));
                versions_dir = Some(PathBuf::from(d));
            }
            Err(e) => {
                return error_entry(
                    &m.name,
                    m.label.as_deref(),
                    Some(m),
                    manifest_path,
                    available,
                    format!("versions_dir: {e}"),
                )
            }
        }
    }
    let version = if versioned {
        let v = resolve_version(
            ctx.versions.get(&m.name).map(String::as_str),
            m.version.as_deref(),
            &available,
        );
        if v.is_none() {
            let where_ = versions_dir
                .as_ref()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            let msg =
                format!("no version found: install one under {where_} or choose one in Settings");
            return error_entry(
                &m.name,
                m.label.as_deref(),
                Some(m),
                manifest_path,
                available,
                msg,
            );
        }
        v
    } else {
        None
    };
    if let Some(v) = &version {
        vars.insert("version".into(), v.clone());
    }

    match resolve_with_vars(
        m,
        manifest_path,
        ctx,
        &vars,
        version.clone(),
        versions_dir,
        &available,
    ) {
        Ok(entry) => entry,
        Err(msg) => error_entry(
            &m.name,
            m.label.as_deref(),
            Some(m),
            manifest_path,
            available,
            msg,
        ),
    }
}

fn resolve_with_vars(
    m: &Manifest,
    manifest_path: &Path,
    ctx: &LoadCtx,
    vars: &Vars,
    version: Option<String>,
    versions_dir: Option<PathBuf>,
    available: &[String],
) -> Result<ServiceEntry, String> {
    let ex = |field: &str, s: &str| expand(s, vars).map_err(|e| format!("{field}: {e}"));
    let ex_opt = |field: &str, s: &Option<String>| s.as_deref().map(|s| ex(field, s)).transpose();

    let bin = ex("bin", &m.bin)?;
    let cwd = match ex_opt("cwd", &m.cwd)? {
        Some(c) => PathBuf::from(c),
        None => Path::new(&bin)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default(),
    };
    let args = m
        .args
        .iter()
        .map(|a| ex("args", a))
        .collect::<Result<Vec<_>, _>>()?;
    let env = m
        .env
        .iter()
        .map(|(k, v)| ex("env", v).map(|v| (k.clone(), v)))
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let pid_file = ex_opt("pid_file", &m.pid_file)?.map(PathBuf::from);
    let main_config = ex_opt("main_config", &m.main_config)?.map(PathBuf::from);
    let open_url = match ex_opt("open_url", &m.open_url)? {
        Some(u) => Some(u),
        None if m.health == HealthKind::Http => Some(m.port.filter(|&p| p != 80).map_or_else(
            || "http://localhost".to_string(),
            |p| format!("http://localhost:{p}"),
        )),
        None => None,
    };

    let stop = m
        .stop
        .as_ref()
        .map(|s| -> Result<ResolvedStop, String> {
            let action = match (&s.bin, &s.event) {
                (Some(bin), _) => StopAction::Command {
                    bin: PathBuf::from(ex("stop.bin", bin)?),
                    // `{pid}` stays for stop time (the PID Pilotlight launched)
                    args: s
                        .args
                        .iter()
                        .map(|a| {
                            a.split("{pid}")
                                .map(|part| ex("stop.args", part))
                                .collect::<Result<Vec<_>, _>>()
                                .map(|parts| parts.join("{pid}"))
                        })
                        .collect::<Result<Vec<_>, _>>()?,
                },
                (None, Some(events)) => StopAction::Event(events.names()),
                (None, None) => return Err("[stop] needs bin or event".into()),
            };
            Ok(ResolvedStop {
                action,
                timeout_ms: s.timeout_ms,
                require_port_owner: s.require_port_owner,
            })
        })
        .transpose()?;

    let mut logs = Vec::new();
    for l in &m.logs {
        logs.push(LogSource {
            id: format!("{}:{}", m.name, l.id),
            label: l.label.clone(),
            path: ex("logs.path", &l.path)?,
        });
    }
    let console_log = ctx.logs.join(format!("{}.console.log", m.name));
    logs.push(LogSource {
        id: format!("{}:console", m.name),
        label: "Console output".into(),
        path: console_log.to_string_lossy().into_owned(),
    });

    let mut php_hooks = Vec::new();
    for h in &m.php_hooks {
        php_hooks.push(ResolvedHook {
            kind: h.kind,
            file: ex_opt("php_hooks.file", &h.file)?.map(PathBuf::from),
            template: ex_opt("php_hooks.template", &h.template)?.map(PathBuf::from),
            output: ex_opt("php_hooks.output", &h.output)?.map(PathBuf::from),
            only: h.only,
        });
    }

    // `{root}/bin/<folder>/...`: only a bin inside a folder has a service dir
    let prefix = format!("{}/bin/", fwd(ctx.root));
    let bin_fwd = bin.replace(std::path::MAIN_SEPARATOR, "/");
    let service_dir = bin_fwd
        .get(..prefix.len())
        .filter(|p| p.eq_ignore_ascii_case(&prefix))
        .and_then(|p| {
            bin_fwd[prefix.len()..]
                .split_once('/')
                .map(|(first, _)| PathBuf::from(format!("{p}{first}")))
        });

    let resolved = ResolvedService {
        name: m.name.clone(),
        label: m.label.clone().unwrap_or_else(|| m.name.clone()),
        enabled: m.enabled,
        order: m.order,
        version: version.clone(),
        versions_dir,
        laragon_section: m.laragon_section.clone().unwrap_or_else(|| m.name.clone()),
        bin: PathBuf::from(&bin),
        args,
        raw_args: None,
        cwd,
        port: m.port,
        extra_ports: m.extra_ports.clone(),
        health: m.health,
        health_path: m.health_path.clone(),
        start_timeout_ms: m.start_timeout_ms,
        env,
        pid_file,
        main_config,
        stop,
        logs,
        console_log,
        service_dir,
        php_hooks,
        pool: Vec::new(),
    };
    let info = ServiceInfo {
        name: resolved.name.clone(),
        label: resolved.label.clone(),
        enabled: resolved.enabled,
        order: resolved.order,
        version,
        versions: available.to_vec(),
        bin: Some(bin),
        main_config: resolved
            .main_config
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        open_label: open_url.as_ref().map(|_| {
            m.open_label
                .clone()
                .unwrap_or_else(|| "Open localhost".into())
        }),
        open_url,
        port: resolved.port,
        extra_ports: resolved.extra_ports.clone(),
        health: resolved.health,
        logs: resolved.logs.clone(),
        manifest_path: manifest_path.to_string_lossy().into_owned(),
        error: None,
    };
    Ok(ServiceEntry {
        info,
        resolved: Some(resolved),
    })
}

/// Turns loaded manifests into entries sorted by (order, name). Broken files become entries
/// with `error` set (named after the file stem).
pub fn build_entries(loaded: &[Loaded], ctx: &LoadCtx) -> Vec<ServiceEntry> {
    let mut out: Vec<ServiceEntry> = loaded
        .iter()
        .map(|l| match &l.manifest {
            Ok(m) => build_entry(m, &l.path, ctx),
            Err(e) => error_entry(&l.stem, None, None, &l.path, Vec::new(), e.clone()),
        })
        .collect();
    out.sort_by(|a, b| {
        a.info
            .order
            .cmp(&b.info.order)
            .then_with(|| a.info.name.cmp(&b.info.name))
    });
    out
}

/// Loads `services_dir` and resolves it against `ctx`.
pub fn load_services(services_dir: &Path, ctx: &LoadCtx) -> Vec<ServiceEntry> {
    build_entries(&load_dir(services_dir), ctx)
}

pub struct LoadOutcome {
    pub entries: Vec<ServiceEntry>,
    pub mode: Mode,
    /// True if versions were seeded from laragon.ini during this load.
    pub seeded: bool,
    /// Set if seeding happened but saving pilotlight.json failed.
    pub save_error: Option<String>,
}

/// The production entry point: detects the mode, seeds `cfg.versions` from laragon.ini once
/// (laragon mode only; saves pilotlight.json when it changed), then resolves every manifest.
pub fn load_all(paths: &AppPaths, cfg: &mut PilotlightJson) -> LoadOutcome {
    let root = cfg.root_path();
    let mode = config::detect_mode(&root);
    let loaded = load_dir(&paths.services);
    let mut seeded = false;
    let mut save_error = None;
    if mode == Mode::Laragon
        && crate::compat::laragon::seed_versions(&root, cfg, &seed_pairs(&loaded))
    {
        seeded = true;
        if let Err(e) = config::save(paths, cfg) {
            save_error = Some(format!("could not save pilotlight.json: {e}"));
        }
    }
    let hostname = std::env::var("COMPUTERNAME").unwrap_or_default();
    let ctx = LoadCtx {
        root: &root,
        home: &paths.home,
        logs: &paths.logs,
        hostname: &hostname,
        versions: &cfg.versions,
        list_dirs: &fs_list_dirs,
    };
    let entries = build_entries(&loaded, &ctx);
    LoadOutcome {
        entries,
        mode,
        seeded,
        save_error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compat::laragon::seed_from_ini;
    use crate::seed;
    use crate::util::ini::testdata::LARAGON_INI;
    use crate::util::paths::norm;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn fake_laragon_dirs(dir: &Path) -> Vec<String> {
        match norm(&dir.to_string_lossy()).as_str() {
            "c:\\laragon\\bin\\apache" => s(&["httpd-2.4.54-win64-VS16"]),
            "c:\\laragon\\bin\\mysql" => s(&["mysql-8.3.0-winx64"]),
            "c:\\laragon\\bin\\nginx" => s(&["nginx-1.22.0"]),
            "c:\\laragon\\bin\\redis" => s(&["redis-x64-5.0.14.1"]),
            "c:\\laragon\\bin\\postgresql" => s(&["postgresql-18.7"]),
            "c:\\laragon\\bin\\memcached" => s(&["memcached-1.4.5", "memcached-1.6.8-win64-mingw"]),
            "c:\\laragon\\bin\\php" => s(&[
                "php-8.3.6-nts-Win32-vs16-x64",
                "php-8.4.27-nts-Win32-vs17-x64",
                "php-8.4.8-nts-Win32-vs17-x64",
            ]),
            _ => Vec::new(),
        }
    }

    fn p(e: &ServiceEntry) -> &ResolvedService {
        e.resolved
            .as_ref()
            .unwrap_or_else(|| panic!("{} unresolved: {:?}", e.info.name, e.info.error))
    }

    fn paths_of(v: &[PathBuf]) -> Vec<String> {
        v.iter().map(|p| p.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn every_default_resolves_to_exact_paths_against_laragon_ini() {
        let home = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        seed::seed_defaults(&paths).unwrap();

        let loaded = load_dir(&paths.services);
        assert_eq!(loaded.len(), 8);
        assert!(
            loaded.iter().all(|l| l.manifest.is_ok()),
            "{:?}",
            loaded.iter().map(|l| &l.manifest).collect::<Vec<_>>()
        );

        let mut versions = BTreeMap::new();
        assert!(seed_from_ini(
            LARAGON_INI,
            &mut versions,
            &seed_pairs(&loaded)
        ));
        assert_eq!(versions["php"], "php-8.4.8-nts-Win32-vs17-x64");

        let logs = Path::new("C:/pilotlight-home/logs");
        let ctx = LoadCtx {
            root: Path::new("C:/laragon"),
            home: Path::new("C:/pilotlight-home"),
            logs,
            hostname: "DESKTOP-NOX",
            versions: &versions,
            list_dirs: &fake_laragon_dirs,
        };
        let entries = build_entries(&loaded, &ctx);
        let names: Vec<_> = entries.iter().map(|e| e.info.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "mysql",
                "postgresql",
                "apache",
                "php-fcgi",
                "nginx",
                "redis",
                "memcached",
                "mailpit"
            ]
        );
        assert!(
            entries.iter().all(|e| e.info.error.is_none()),
            "{:?}",
            entries.iter().map(|e| &e.info.error).collect::<Vec<_>>()
        );

        let by = |n: &str| p(entries.iter().find(|e| e.info.name == n).unwrap());

        let my = by("mysql");
        assert_eq!(my.version.as_deref(), Some("mysql-8.3.0-winx64"));
        assert_eq!(
            my.bin.to_string_lossy(),
            "C:/laragon/bin/mysql/mysql-8.3.0-winx64/bin/mysqld.exe"
        );
        assert_eq!(
            my.args,
            ["--defaults-file=C:/laragon/bin/mysql/mysql-8.3.0-winx64/my.ini"]
        );
        assert_eq!(
            my.cwd.to_string_lossy(),
            "C:/laragon/bin/mysql/mysql-8.3.0-winx64"
        );
        assert_eq!(
            my.service_dir.as_ref().unwrap().to_string_lossy(),
            "C:/laragon/bin/mysql"
        );
        let my_stop = my.stop.as_ref().expect("mysql has a graceful stop");
        assert_eq!(
            my_stop.action,
            StopAction::Event(vec![
                "mysqld{pid}_shutdown".into(),
                "MySQLShutdown{pid}".into()
            ])
        );
        assert!(my_stop.require_port_owner);
        assert_eq!(my.start_timeout_ms, 30000);
        assert_eq!(my.logs[0].id, "mysql:error");
        assert_eq!(my.logs[0].path, "C:/laragon/data/mysql-8/DESKTOP-NOX.err");
        assert_eq!(my.logs[1].id, "mysql:console");
        assert_eq!(my.console_log, logs.join("mysql.console.log"));

        let pg = by("postgresql");
        let pg_base = "C:/laragon/bin/postgresql/postgresql-18.7";
        assert!(!pg.enabled, "off until Setup installs it");
        assert_eq!(
            pg.bin.to_string_lossy(),
            format!("{pg_base}/bin/postgres.exe")
        );
        assert_eq!(
            pg.args,
            [format!("--config-file={pg_base}/postgresql.conf")]
        );
        assert_eq!(pg.port, Some(5432));
        let pg_stop = pg.stop.as_ref().expect("postgresql has a graceful stop");
        assert_eq!(
            pg_stop.action,
            StopAction::Command {
                bin: format!("{pg_base}/bin/pg_ctl.exe").into(),
                args: s(&["kill", "INT", "{pid}"])
            }
        );
        assert!(!pg_stop.require_port_owner);

        let ap = by("apache");
        let base = "C:/laragon/bin/apache/httpd-2.4.54-win64-VS16";
        assert_eq!(ap.bin.to_string_lossy(), format!("{base}/bin/httpd.exe"));
        assert_eq!(ap.cwd.to_string_lossy(), base);
        assert_eq!(
            ap.pid_file.as_ref().unwrap().to_string_lossy(),
            format!("{base}/logs/httpd.pid")
        );
        assert_eq!(
            ap.main_config.as_ref().unwrap().to_string_lossy(),
            format!("{base}/conf/httpd.conf")
        );
        assert_eq!(
            entries
                .iter()
                .find(|e| e.info.name == "apache")
                .unwrap()
                .info
                .main_config
                .as_deref(),
            Some(&*format!("{base}/conf/httpd.conf"))
        );
        assert_eq!(ap.port, Some(80));
        let ap_info = &entries
            .iter()
            .find(|e| e.info.name == "apache")
            .unwrap()
            .info;
        assert_eq!(
            (ap_info.open_url.as_deref(), ap_info.open_label.as_deref()),
            (Some("http://localhost"), Some("Open localhost"))
        );
        let mp_info = &entries
            .iter()
            .find(|e| e.info.name == "mailpit")
            .unwrap()
            .info;
        assert_eq!(
            (mp_info.open_url.as_deref(), mp_info.open_label.as_deref()),
            (Some("http://localhost:8025"), Some("Open inbox"))
        );
        let my_info = &entries
            .iter()
            .find(|e| e.info.name == "mysql")
            .unwrap()
            .info;
        assert_eq!(my_info.open_url, None);
        assert_eq!(ap.health, HealthKind::Http);
        assert_eq!(
            ap.logs.iter().map(|l| l.path.clone()).collect::<Vec<_>>()[..2],
            [
                format!("{base}/logs/error.log"),
                format!("{base}/logs/access.log")
            ]
        );
        assert_eq!(ap.php_hooks.len(), 2);
        assert_eq!(ap.php_hooks[0].kind, HookKind::Rewrite);
        assert_eq!(
            ap.php_hooks[0].file.as_ref().unwrap().to_string_lossy(),
            "C:/laragon/etc/apache2/fcgid.conf"
        );
        assert_eq!(ap.php_hooks[0].only, HookOnly::Laragon);
        assert_eq!(ap.php_hooks[1].kind, HookKind::Template);
        assert_eq!(
            ap.php_hooks[1].template.as_ref().unwrap().to_string_lossy(),
            "C:/pilotlight-home/templates/apache-php.conf.tpl"
        );
        assert_eq!(
            ap.php_hooks[1].output.as_ref().unwrap().to_string_lossy(),
            "C:/laragon/etc/pilotlight/apache-php.conf"
        );
        assert_eq!(ap.php_hooks[1].only, HookOnly::Standalone);

        let fcgi = by("php-fcgi");
        assert_eq!(
            fcgi.bin.to_string_lossy(),
            "C:/laragon/bin/php/php-8.4.8-nts-Win32-vs17-x64/php-cgi.exe"
        );
        assert_eq!(
            fcgi.env["PHPRC"],
            "C:/laragon/bin/php/php-8.4.8-nts-Win32-vs17-x64"
        );
        assert_eq!(fcgi.env["PHP_FCGI_MAX_REQUESTS"], "0");

        // the web server choice decides the enabled side
        let mut flipped = entries.clone();
        apply_web_server(&mut flipped, "nginx");
        let on = |es: &[ServiceEntry], n: &str| {
            es.iter().find(|e| e.info.name == n).unwrap().info.enabled
        };
        assert!(
            !on(&flipped, "apache")
                && on(&flipped, "nginx")
                && on(&flipped, "php-fcgi")
                && on(&flipped, "mysql")
        );
        apply_web_server(&mut flipped, "apache");
        assert!(on(&flipped, "apache") && !on(&flipped, "nginx") && !on(&flipped, "php-fcgi"));
        assert!(flipped
            .iter()
            .filter_map(|e| e.resolved.as_ref())
            .all(|r| r.enabled == on(&flipped, &r.name)));

        let ng = by("nginx");
        assert!(!ng.enabled);
        assert_eq!(
            ng.bin.to_string_lossy(),
            "C:/laragon/bin/nginx/nginx-1.22.0/nginx.exe"
        );
        assert_eq!(
            ng.pid_file.as_ref().unwrap().to_string_lossy(),
            "C:/laragon/bin/nginx/nginx-1.22.0/logs/nginx.pid"
        );

        let re = by("redis");
        assert_eq!(
            re.bin.to_string_lossy(),
            "C:/laragon/bin/redis/redis-x64-5.0.14.1/redis-server.exe"
        );
        assert_eq!(re.args, ["redis.windows.conf"]);
        assert_eq!(
            re.cwd.to_string_lossy(),
            "C:/laragon/bin/redis/redis-x64-5.0.14.1"
        );
        assert_eq!(re.logs.len(), 1);

        let mc = by("memcached");
        assert_eq!(mc.version.as_deref(), Some("memcached-1.6.8-win64-mingw"));
        assert_eq!(
            mc.bin.to_string_lossy(),
            "C:/laragon/bin/memcached/memcached-1.6.8-win64-mingw/memcached.exe"
        );
        // no cwd in the manifest: the bin's directory
        assert_eq!(
            mc.cwd.to_string_lossy(),
            "C:/laragon/bin/memcached/memcached-1.6.8-win64-mingw"
        );
        assert_eq!(
            paths_of(&[mc.service_dir.clone().unwrap()]),
            ["C:/laragon/bin/memcached"]
        );

        let mp = by("mailpit");
        assert_eq!(mp.version, None);
        assert!(mp.versions_dir.is_none());
        assert_eq!(
            mp.bin.to_string_lossy(),
            "C:/laragon/bin/mailpit/mailpit.exe"
        );
        assert_eq!(
            mp.service_dir.as_ref().unwrap().to_string_lossy(),
            "C:/laragon/bin/mailpit"
        );
        assert_eq!((mp.port, mp.extra_ports.clone()), (Some(8025), vec![1025]));
        assert_eq!(mp.args[1], "127.0.0.1:8025");

        // info.versions lists the discovered folders, newest first
        let mem_info = &entries
            .iter()
            .find(|e| e.info.name == "memcached")
            .unwrap()
            .info;
        assert_eq!(
            mem_info.versions,
            ["memcached-1.6.8-win64-mingw", "memcached-1.4.5"]
        );
        assert_eq!(
            ctx.php_folder().as_deref(),
            Some("php-8.4.8-nts-Win32-vs17-x64")
        );
    }

    fn manifest(name: &str, extra: &str) -> String {
        format!("name = \"{name}\"\nbin = \"{{root}}/bin/{name}/{{version}}/{name}.exe\"\n{extra}")
    }

    fn ctx_with<'a>(
        versions: &'a BTreeMap<String, String>,
        list: &'a dyn Fn(&Path) -> Vec<String>,
    ) -> LoadCtx<'a> {
        LoadCtx {
            root: Path::new("C:/r"),
            home: Path::new("C:/h"),
            logs: Path::new("C:/h/logs"),
            hostname: "H",
            versions,
            list_dirs: list,
        }
    }

    #[test]
    fn version_precedence_pilotlight_json_then_manifest_then_newest() {
        let list = |_: &Path| s(&["x-1.9", "x-1.10", "x-1.2"]);
        let mut versions = BTreeMap::new();

        // nothing configured, manifest has no version: newest by numbers (1.10, not lexical 1.9)
        let m = parse_manifest(&manifest("x", "")).unwrap();
        let e = build_entry(&m, Path::new("x.toml"), &ctx_with(&versions, &list));
        assert_eq!(p(&e).version.as_deref(), Some("x-1.10"));
        assert_eq!(e.info.versions, ["x-1.10", "x-1.9", "x-1.2"]);

        // manifest version beats newest
        let m = parse_manifest(&manifest("x", "version = \"x-1.2\"\n")).unwrap();
        let e = build_entry(&m, Path::new("x.toml"), &ctx_with(&versions, &list));
        assert_eq!(p(&e).version.as_deref(), Some("x-1.2"));
        assert_eq!(p(&e).bin.to_string_lossy(), "C:/r/bin/x/x-1.2/x.exe");

        // pilotlight.json (here: as seeded from the ini) beats the manifest
        versions.insert("x".into(), "x-1.9".into());
        let e = build_entry(&m, Path::new("x.toml"), &ctx_with(&versions, &list));
        assert_eq!(p(&e).version.as_deref(), Some("x-1.9"));

        // pilotlight.json pointing at a vanished folder is ignored
        versions.insert("x".into(), "x-0.1".into());
        let e = build_entry(&m, Path::new("x.toml"), &ctx_with(&versions, &list));
        assert_eq!(p(&e).version.as_deref(), Some("x-1.2"));
    }

    #[test]
    fn seeding_never_overwrites_a_pilotlight_json_choice() {
        let mut versions = BTreeMap::new();
        versions.insert("mysql".to_string(), "mysql-8.0.40-winx64".to_string());
        seed_from_ini(
            LARAGON_INI,
            &mut versions,
            &[("mysql".into(), "mysql".into())],
        );
        assert_eq!(versions["mysql"], "mysql-8.0.40-winx64");
    }

    #[test]
    fn laragon_section_overrides_the_seed_key() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("pg.toml"),
            manifest("pg", "laragon_section = \"postgresql\"\n"),
        )
        .unwrap();
        let loaded = load_dir(dir.path());
        let pairs = seed_pairs(&loaded);
        assert!(pairs.contains(&("pg".to_string(), "postgresql".to_string())));
        assert!(pairs.contains(&("php".to_string(), "php".to_string())));
    }

    #[test]
    fn no_versions_anywhere_is_an_entry_error() {
        let list = |_: &Path| Vec::new();
        let versions = BTreeMap::new();
        let m = parse_manifest(&manifest("x", "")).unwrap();
        let e = build_entry(&m, Path::new("x.toml"), &ctx_with(&versions, &list));
        assert!(e.resolved.is_none());
        assert!(e
            .info
            .error
            .as_deref()
            .unwrap()
            .contains("no version found"));
    }

    #[test]
    fn unknown_placeholder_and_unset_version_are_errors() {
        let list = |_: &Path| s(&["v1"]);
        let versions = BTreeMap::new();
        let m = parse_manifest("name = \"x\"\nbin = \"{root}/{oops}/x.exe\"").unwrap();
        let e = build_entry(&m, Path::new("x.toml"), &ctx_with(&versions, &list));
        assert!(e
            .info
            .error
            .as_deref()
            .unwrap()
            .contains("unknown placeholder {oops}"));
        // {port} is known but this manifest declares no port
        let m = parse_manifest("name = \"x\"\nbin = \"{root}/bin/x.exe\"\nargs = [\"--p={port}\"]")
            .unwrap();
        let e = build_entry(&m, Path::new("x.toml"), &ctx_with(&versions, &list));
        assert!(e.info.error.as_deref().unwrap().contains("{port}"));
    }

    #[test]
    fn deny_unknown_fields_and_validation() {
        assert!(
            parse_manifest("name = \"x\"\nbin = \"b\"\nversion_from = \"x\"")
                .unwrap_err()
                .contains("version_from")
        );
        assert!(parse_manifest("name = \"X\"\nbin = \"b\"")
            .unwrap_err()
            .contains("invalid name"));
        assert!(parse_manifest("name = \"x y\"\nbin = \"b\"").is_err());
        assert!(parse_manifest("name = \"x\"").is_err()); // bin is required
        assert!(
            parse_manifest("name = \"x\"\nbin = \"b\"\n[stop]\nbin = \"s\"\nbogus = 1").is_err()
        );
        assert!(parse_manifest("name = \"x\"\nbin = \"b\"\nhealth = \"udp\"").is_err());
        assert!(parse_manifest(
            "name = \"x\"\nbin = \"b\"\n[[logs]]\nid = \"console\"\nlabel = \"l\"\npath = \"p\""
        )
        .is_err());
        assert!(
            parse_manifest("name = \"x\"\nbin = \"b\"\n[[php_hooks]]\nkind = \"rewrite\"")
                .unwrap_err()
                .contains("file")
        );
        assert!(parse_manifest(
            "name = \"x\"\nbin = \"b\"\n[[php_hooks]]\nkind = \"template\"\ntemplate = \"t\""
        )
        .unwrap_err()
        .contains("output"));
        let m = parse_manifest("name = \"x\"\nbin = \"b\"").unwrap();
        assert!(m.enabled);
        assert_eq!(
            (
                m.order,
                m.start_timeout_ms,
                m.health_path.as_str(),
                m.health
            ),
            (0, 15000, "/", HealthKind::Process)
        );
        let m = parse_manifest("name = \"x\"\nbin = \"b\"\n[stop]\nbin = \"s\"").unwrap();
        let st = m.stop.unwrap();
        assert_eq!((st.timeout_ms, st.require_port_owner), (10000, true));
        assert!(parse_manifest(
            "name = \"x\"
bin = \"b\"
[stop]
event = \"mysqld{pid}_shutdown\""
        )
        .is_ok());
        assert!(parse_manifest(
            "name = \"x\"
bin = \"b\"
[stop]
event = \"a b\""
        )
        .unwrap_err()
        .contains("stop.event"));
        assert!(parse_manifest(
            "name = \"x\"
bin = \"b\"
[stop]
event = \"{pid}\""
        )
        .is_err());
        assert!(parse_manifest(
            "name = \"x\"
bin = \"b\"
[stop]
bin = \"s\"
event = \"e\""
        )
        .unwrap_err()
        .contains("exactly one"));
        assert!(parse_manifest(
            "name = \"x\"
bin = \"b\"
[stop]
timeout_ms = 5"
        )
        .unwrap_err()
        .contains("exactly one"));
    }

    #[test]
    fn one_bad_file_does_not_block_the_others() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("a-good.toml"),
            "name = \"a\"\nbin = \"{root}/bin/a.exe\"\norder = 2",
        )
        .unwrap();
        std::fs::write(dir.path().join("b-broken.toml"), "name = \"b\"\nbin = ").unwrap();
        std::fs::write(
            dir.path().join("c-unknown.toml"),
            "name = \"c\"\nbin = \"x\"\nwat = 1",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("d-good.toml"),
            "name = \"d\"\nbin = \"{root}/bin/d.exe\"\norder = 1",
        )
        .unwrap();
        std::fs::write(dir.path().join("notes.txt"), "ignored").unwrap();

        let versions = BTreeMap::new();
        let list = |_: &Path| Vec::new();
        let entries = load_services(dir.path(), &ctx_with(&versions, &list));
        assert_eq!(entries.len(), 4);
        let names: Vec<_> = entries.iter().map(|e| e.info.name.as_str()).collect();
        assert_eq!(names, ["b-broken", "c-unknown", "d", "a"]); // errors sort first (order 0)
        assert!(entries[0].info.error.is_some() && entries[0].resolved.is_none());
        assert!(entries[1].info.error.as_deref().unwrap().contains("wat"));
        assert!(entries[2].info.error.is_none() && entries[3].info.error.is_none());
        assert_eq!(p(&entries[2]).bin.to_string_lossy(), "C:/r/bin/d.exe");
    }

    #[test]
    fn duplicate_name_errors_the_later_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("one.toml"), "name = \"dup\"\nbin = \"b\"").unwrap();
        std::fs::write(dir.path().join("two.toml"), "name = \"dup\"\nbin = \"c\"").unwrap();
        let loaded = load_dir(dir.path());
        assert!(loaded[0].manifest.is_ok());
        let err = loaded[1].manifest.as_ref().unwrap_err();
        assert!(
            err.contains("duplicate") && err.contains("one.toml"),
            "{err}"
        );
        let versions = BTreeMap::new();
        let list = |_: &Path| Vec::new();
        let entries = build_entries(&loaded, &ctx_with(&versions, &list));
        assert_eq!(entries.iter().filter(|e| e.info.error.is_some()).count(), 1);
    }

    #[test]
    fn standalone_fixture_root_resolves_without_laragon() {
        let root = tempfile::tempdir().unwrap();
        for d in [
            "bin/php/php-8.3.1-nts-Win32-vs16-x64",
            "bin/php/php-8.4.2-nts-Win32-vs17-x64",
            "bin/apache/httpd-2.4.62-win64-VS17",
        ] {
            std::fs::create_dir_all(root.path().join(d)).unwrap();
        }
        std::fs::create_dir_all(root.path().join("bin/mailpit")).unwrap();
        assert_eq!(config::detect_mode(root.path()), Mode::Standalone);

        let home = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        seed::seed_defaults(&paths).unwrap();
        let mut cfg = PilotlightJson {
            root: root.path().to_string_lossy().into_owned(),
            versions: BTreeMap::new(),
            prefs: Default::default(),
            sites_php: Default::default(),
            site_procs: Default::default(),
            hidden_actions: Default::default(),
            schedules: Default::default(),
            profiles: Default::default(),
        };

        let out = load_all(&paths, &mut cfg);
        assert_eq!(out.mode, Mode::Standalone);
        assert!(!out.seeded, "standalone must not read laragon.ini");
        assert!(cfg.versions.is_empty());
        assert!(!paths.config_file.exists());
        assert!(!crate::services::guard::guard_applies(out.mode));

        let ap = out
            .entries
            .iter()
            .find(|e| e.info.name == "apache")
            .unwrap();
        assert_eq!(p(ap).version.as_deref(), Some("httpd-2.4.62-win64-VS17"));
        // mysql has no folders here: an error entry, not a panic, and the others are fine
        let my = out.entries.iter().find(|e| e.info.name == "mysql").unwrap();
        assert!(my.info.error.is_some());
        let mp = out
            .entries
            .iter()
            .find(|e| e.info.name == "mailpit")
            .unwrap();
        assert!(mp.info.error.is_none());
        assert!(p(mp)
            .bin
            .to_string_lossy()
            .ends_with("bin/mailpit/mailpit.exe"));
    }

    #[test]
    fn laragon_root_seeds_once_and_saves() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("usr")).unwrap();
        std::fs::write(root.path().join("usr/laragon.ini"), LARAGON_INI).unwrap();
        std::fs::create_dir_all(root.path().join("bin/apache/httpd-2.4.54-win64-VS16")).unwrap();
        std::fs::create_dir_all(root.path().join("bin/apache/httpd-2.4.99-win64-VS16")).unwrap();

        let home = tempfile::tempdir().unwrap();
        let paths = AppPaths::from_home(home.path().to_path_buf(), false);
        seed::seed_defaults(&paths).unwrap();
        let mut cfg = PilotlightJson {
            root: root.path().to_string_lossy().into_owned(),
            versions: BTreeMap::new(),
            prefs: Default::default(),
            sites_php: Default::default(),
            site_procs: Default::default(),
            hidden_actions: Default::default(),
            schedules: Default::default(),
            profiles: Default::default(),
        };

        let out = load_all(&paths, &mut cfg);
        assert_eq!(out.mode, Mode::Laragon);
        assert!(out.seeded && out.save_error.is_none());
        assert_eq!(cfg.versions["apache"], "httpd-2.4.54-win64-VS16");
        assert_eq!(cfg.versions["php"], "php-8.4.8-nts-Win32-vs17-x64");
        let saved = config::load_from(&paths.config_file, Path::new("nowhere")).unwrap();
        assert_eq!(saved, cfg);
        // the ini choice beats the newer folder
        let ap = out
            .entries
            .iter()
            .find(|e| e.info.name == "apache")
            .unwrap();
        assert_eq!(p(ap).version.as_deref(), Some("httpd-2.4.54-win64-VS16"));

        // second load: nothing new to seed
        let again = load_all(&paths, &mut cfg);
        assert!(!again.seeded);
    }

    #[test]
    fn empty_root_gives_error_entries() {
        let versions = BTreeMap::new();
        let list = |_: &Path| Vec::new();
        let ctx = LoadCtx {
            root: Path::new(""),
            home: Path::new("C:/h"),
            logs: Path::new("C:/h/logs"),
            hostname: "H",
            versions: &versions,
            list_dirs: &list,
        };
        let m = parse_manifest("name = \"x\"\nbin = \"b\"").unwrap();
        assert!(build_entry(&m, Path::new("x.toml"), &ctx)
            .info
            .error
            .unwrap()
            .contains("root"));
    }

    #[test]
    fn hook_only_filters_by_mode() {
        assert!(
            HookOnly::Always.applies(Mode::Laragon) && HookOnly::Always.applies(Mode::Standalone)
        );
        assert!(
            HookOnly::Laragon.applies(Mode::Laragon)
                && !HookOnly::Laragon.applies(Mode::Standalone)
        );
        assert!(
            !HookOnly::Standalone.applies(Mode::Laragon)
                && HookOnly::Standalone.applies(Mode::Standalone)
        );
    }

    #[test]
    fn newest_first_sorts_numerically_then_lexically() {
        let mut v = s(&["php-8.4.8-nts", "php-8.4.27-nts", "php-8.3.6-nts", "a", "b"]);
        sort_newest_first(&mut v);
        assert_eq!(
            v,
            ["php-8.4.27-nts", "php-8.4.8-nts", "php-8.3.6-nts", "b", "a"]
        );
        assert_eq!(
            resolve_version(Some("PHP-8.3.6-NTS"), None, &v).as_deref(),
            Some("php-8.3.6-nts")
        );
    }
}
