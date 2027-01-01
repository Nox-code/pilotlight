//! DTOs shared with the frontend (camelCase on the wire). Their TypeScript is generated from here
//! into src/lib/bindings by `cargo test` (see `bindings`): change a type, run the tests, commit both.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::CmdError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum ServiceState {
    Stopped,
    Starting,
    Running,
    Stopping,
    Crashed,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum HealthKind {
    Tcp,
    Http,
    Process,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Laragon,
    Standalone,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub root: String,
    pub root_valid: bool,
    pub mode: Mode,
    pub versions: HashMap<String, String>,
    pub home: String,
    pub home_fallback: bool,
    /// This `pilotlight.exe`, for the command that adds Pilotlight to an AI agent.
    pub exe: String,
    pub services_dir: String,
    pub scripts_dir: String,
    pub actions_dir: String,
    pub logs_dir: String,
    pub backups_dir: String,
    pub prefs: crate::config::Prefs,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LogSource {
    pub id: String,
    pub label: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ServiceInfo {
    pub name: String,
    pub label: String,
    pub enabled: bool,
    pub order: i32,
    pub version: Option<String>,
    pub versions: Vec<String>,
    pub bin: Option<String>,
    pub main_config: Option<String>,
    /// Link for the card (localhost URL) and its text.
    pub open_url: Option<String>,
    pub open_label: Option<String>,
    pub port: Option<u16>,
    pub extra_ports: Vec<u16>,
    pub health: HealthKind,
    pub logs: Vec<LogSource>,
    pub manifest_path: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatus {
    pub name: String,
    pub state: ServiceState,
    pub pid: Option<u32>,
    /// unix ms
    pub started_at: Option<u64>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProcessRef {
    pub pid: u32,
    pub name: String,
    pub exe: Option<String>,
    /// Windows service name hosting this PID, if any.
    pub service: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PortStatus {
    Free { port: u16 },
    Ours { port: u16, pid: u32 },
    Conflict { port: u16, owner: ProcessRef },
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ServiceSample {
    pub name: String,
    pub state: ServiceState,
    pub pids: Vec<u32>,
    /// % of the whole machine
    pub cpu: f32,
    pub mem_bytes: u64,
    pub uptime_secs: Option<u64>,
    pub ports: Vec<PortStatus>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MonitorTick {
    pub ts: u64,
    pub laragon_running: bool,
    pub cpu_count: u32,
    pub services: Vec<ServiceSample>,
    pub total_cpu: f32,
    pub total_mem_bytes: u64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ActionResult {
    pub name: String,
    pub ok: bool,
    pub error: Option<CmdError>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ActionReport {
    pub results: Vec<ActionResult>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhpVersion {
    pub folder: String,
    pub version: String,
    pub path: String,
    pub has_cgi: bool,
    /// `php.ini` exists in the folder.
    pub has_ini: bool,
}

/// Payload of `services://crashed`: a running service exited on its own.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CrashNotice {
    pub name: String,
    pub label: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    pub name: String,
    /// `<name>.<tld>`
    pub domain: String,
    pub path: String,
    /// `public\` when it has an index file, else the folder itself.
    pub doc_root: String,
    pub laravel: bool,
    /// `storage\logs\*.log` for Laravel sites (newest first).
    pub logs: Vec<LogSource>,
    /// Apache has a current vhost for it (Pilotlight's, or Laragon's own `auto.*.conf`).
    pub vhost: bool,
    /// The hosts file maps the domain.
    pub hosts: bool,
    /// PHP folder this site is pinned to (`None`: the stack's PHP).
    pub php: Option<String>,
    pub procs: Vec<SiteProc>,
    /// The Node version the site asks for, when it says one.
    pub node: Option<SiteNode>,
    /// APP_URL from the site's .env (Laravel sites with a .env).
    pub app_url: Option<String>,
    /// APP_URL points at this site's domain.
    pub app_url_ok: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ArtisanResult {
    pub command: String,
    pub ok: bool,
    pub code: Option<i32>,
    pub output: String,
    pub millis: u64,
}

/// A site's Node request (from `.nvmrc`, `.node-version` or `package.json`) and the Node Pilotlight
/// would use for it.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SiteNode {
    /// The request as written, e.g. `>=20.19`.
    pub wanted: String,
    /// Where it was read from, e.g. `.nvmrc`.
    pub source: String,
    /// The version of the Node folder Pilotlight uses, when its name says it (e.g. `22.12.0`).
    pub installed: Option<String>,
    /// Whether the installed version satisfies the request; `None` when either side is unknown.
    pub ok: Option<bool>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SiteProc {
    pub id: String,
    pub label: String,
    pub command: String,
    pub with_start_all: bool,
    /// Patterns that restart this process when a matching file changes.
    pub restart_on: Vec<String>,
    /// Supervisor key (`site:<site>:<id>`): its status arrives with the services' statuses.
    pub key: String,
    pub log: LogSource,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SitesState {
    /// Sites also answer on https:// (Pilotlight's local CA).
    pub https: bool,
    /// With HTTPS on: whether Windows trusts Pilotlight's CA for this user.
    pub ca_trusted: Option<bool>,
    pub tld: String,
    pub dir: String,
    pub dir_exists: bool,
    pub vhost_dir: String,
    /// Vhost files to write or remove before Apache matches the folder list.
    pub pending: usize,
    pub hosts_missing: Vec<String>,
    /// Standalone mode: whether httpd.conf includes Pilotlight's sites folder.
    pub include: Option<ApacheIncludeStatus>,
    /// The active web server (see `web_server`) has a manifest. Named for history.
    pub has_apache: bool,
    /// `apache` or `nginx`.
    #[ts(type = "\"apache\" | \"nginx\"")]
    pub web_server: String,
    /// An Nginx manifest resolved (an Nginx version is installed).
    pub has_nginx: bool,
    /// The same for Apache, whichever server is active.
    pub has_apache_server: bool,
    pub sites: Vec<Site>,
    /// Links in the sites folder that lead nowhere (target moved or deleted): not served.
    pub broken: Vec<BrokenSite>,
}

/// A junction or symbolic link in the sites folder that Pilotlight can't follow.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BrokenSite {
    /// The link's name in the sites folder.
    pub folder: String,
    pub path: String,
    /// Where it points, when that can be read.
    pub target: Option<String>,
    /// What is wrong and what to do about it.
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SitesApplyReport {
    pub written: usize,
    pub removed: usize,
    pub hosts_updated: bool,
    pub apache_restarted: bool,
    pub warnings: Vec<String>,
    pub state: SitesState,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhpExtension {
    pub name: String,
    pub enabled: bool,
    /// `ext\php_<name>.dll` exists (false: enabled in php.ini but the DLL is missing).
    pub available: bool,
    /// Loaded with `zend_extension=` (opcache, xdebug).
    pub zend: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhpIniInfo {
    pub folder: String,
    pub path: String,
    pub exists: bool,
    /// Templates present: "development" and/or "production".
    pub templates: Vec<String>,
    pub extensions: Vec<PhpExtension>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HookVersion {
    pub file: String,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhpState {
    pub versions: Vec<PhpVersion>,
    pub selected: Option<String>,
    pub ini_version: Option<String>,
    pub hook_versions: Vec<HookVersion>,
    pub path_versions: Vec<String>,
    /// Set when Laragon's Apache loads PHP through mod_php instead of mod_fcgid.
    pub apache_mod_php: Option<ApacheModPhp>,
}

/// Laragon's Apache loading PHP through `etc\apache2\mod_php.conf`: a PHP switch and per-site PHP
/// do not reach it, and only thread-safe builds work with it.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ApacheModPhp {
    /// The httpd.conf that includes mod_php.conf.
    pub main_config: String,
    pub mod_php_conf: String,
    /// The PHP folder mod_php.conf loads, when it names one under `bin\php`.
    pub folder: Option<String>,
    /// Whether that folder still has the Apache module, so Apache can start.
    pub loadable: bool,
    /// Laragon's fcgid.conf, when it is there to switch to.
    pub fcgid_conf: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhpSwitchReport {
    pub from: Option<String>,
    pub to: String,
    pub stopped: Vec<String>,
    pub killed: Vec<ProcessRef>,
    pub path_removed: Vec<String>,
    pub path_added: String,
    pub backups: Vec<String>,
    pub restarted: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum PhpStep {
    Stopping,
    Killing,
    Path,
    Hooks,
    Config,
    Restarting,
    Done,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhpProgress {
    pub step: PhpStep,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhpDone {
    pub ok: bool,
    pub report: Option<PhpSwitchReport>,
    pub error: Option<CmdError>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NukePreview {
    pub targets: Vec<ProcessRef>,
    pub skipped: Vec<ProcessRef>,
    pub path_entries: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NukeFailure {
    pub process: ProcessRef,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NukeReport {
    /// Services Pilotlight was running and stopped first.
    pub stopped: Vec<String>,
    pub killed: Vec<ProcessRef>,
    pub failed: Vec<NukeFailure>,
    pub skipped: Vec<ProcessRef>,
    pub path_removed: Vec<String>,
    pub path_backup: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LogChunk {
    pub path: String,
    pub exists: bool,
    pub offset: u64,
    pub size: u64,
    pub text: String,
    pub reset: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ScriptInfo {
    pub name: String,
    pub path: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ScriptResult {
    pub name: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub output: String,
    pub duration_ms: u64,
    pub log_path: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ApacheIncludeStatus {
    pub main_config: Option<String>,
    pub include_path: String,
    pub included: bool,
}

// ---- new site -----------------------------------------------------------------------------

/// One thing the new site wizard checked before offering its options.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NewSiteCheck {
    pub id: String,
    pub label: String,
    /// "ok", "warn" or "fail".
    #[ts(type = "\"ok\" | \"warn\" | \"fail\"")]
    pub level: String,
    pub detail: String,
    /// What it gates: "all", "php", "php82", "composer", "kit" (starter kits), "assets" (npm
    /// build), "sqlite", "mysql", "wp" (WordPress's PHP needs), "wpdb" (WordPress's MySQL).
    pub gates: Vec<String>,
    /// A one-click fix the UI can offer.
    pub fix: Option<NewSiteFix>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NewSiteFix {
    EnableExtension {
        folder: String,
        name: String,
    },
    CreatePhpIni {
        folder: String,
    },
    /// Ask for the MySQL login (saved in Settings) and check again.
    MysqlLogin {
        user: String,
    },
    /// Pilotlight's MySQL service is stopped: start it and check again.
    StartMysql,
    /// Pilotlight's PostgreSQL service is stopped: start it and check again.
    StartPostgres,
}

/// Whether Pilotlight can talk to the MySQL/MariaDB server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DbServerState {
    /// No MySQL service with a mysql.exe client is configured.
    NoServer,
    /// Pilotlight's service is stopped and nothing answers on its port.
    Stopped,
    /// It should be up (starting or running) but does not answer.
    Unreachable,
    /// It answers but refuses the login from Settings.
    Login,
    Ok,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DbServer {
    pub state: DbServerState,
    pub detail: String,
    pub port: u16,
    pub user: String,
    /// "MariaDB 12.3.3" or "MySQL 8.3.0" once it answered.
    pub version: Option<String>,
    /// It answers, but Pilotlight's own service is not running: some other server owns the port.
    pub external: bool,
    /// HeidiSQL is in `{root}\bin\heidisql`.
    pub heidisql: bool,
    /// mysqldump.exe sits next to the client, so backups work.
    pub can_dump: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DbInfo {
    pub name: String,
    pub tables: u32,
    /// Data plus indexes, as information_schema reports it.
    pub bytes: u64,
    /// mysql, sys, information_schema, performance_schema: shown, never dropped.
    pub system: bool,
    /// Sites whose .env names this database.
    pub sites: Vec<String>,
}

/// A site whose .env uses a MySQL/MariaDB database.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SiteDb {
    pub site: String,
    pub domain: String,
    pub database: String,
    pub exists: bool,
    /// Why Pilotlight's server is not the one it uses (another host or port), if so.
    pub problem: Option<String>,
}

/// Which database server a Databases page request is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum DbEngine {
    /// MySQL or MariaDB (they share `bin\mysql` and the `mysql` service).
    #[default]
    Mysql,
    Postgresql,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DatabasesState {
    /// The server this state describes.
    pub engine: DbEngine,
    /// The servers the stack has (a configured service with its client), MySQL first.
    pub engines: Vec<DbEngine>,
    pub server: DbServer,
    pub databases: Vec<DbInfo>,
    pub sites: Vec<SiteDb>,
    pub backups_dir: String,
    /// This server's files in `backups_dir`, newest first.
    pub backups: Vec<DbBackupFile>,
    /// Automatic backups keep this many per database.
    pub backup_keep: u32,
    /// Database tools Pilotlight can open on this server.
    pub tools: DbTools,
}

/// The database tools on this PC (Setup installs them).
#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DbTools {
    /// Adminer is installed and served at this address (`http://adminer.test/`).
    pub adminer: Option<String>,
    /// Why Adminer cannot open yet, when it cannot.
    pub adminer_problem: Option<String>,
    /// What fixes `adminer_problem`: `apply` (Sites page Apply: vhost and hosts line) or
    /// `start` (start the web server).
    #[ts(type = "\"apply\" | \"start\" | null")]
    pub adminer_fix: Option<String>,
    /// The service that serves the sites (`apache` or `nginx`), for the `start` fix.
    pub web_server: String,
    pub dbeaver: bool,
}

/// One thing checked before a site is shared.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShareCheck {
    pub id: String,
    /// "ok", "warn" or "fail" (fail blocks sharing).
    #[ts(type = "\"ok\" | \"warn\" | \"fail\"")]
    pub level: String,
    pub label: String,
    pub detail: String,
    /// A one-click fix: "trustProxies".
    #[ts(type = "\"trustProxies\" | null")]
    pub fix: Option<String>,
}

/// A site shared through a tunnel.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShareInfo {
    pub site: String,
    pub domain: String,
    pub provider: crate::ops::share::Provider,
    /// "Cloudflare tunnel", "ngrok".
    pub label: String,
    pub state: ServiceState,
    /// The public address, once the tunnel printed it.
    pub url: Option<String>,
    /// The tunnel is connected, so the address answers (DNS may still take a moment).
    pub ready: bool,
    pub error: Option<String>,
    pub started_at: Option<u64>,
    pub log: LogSource,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SharesState {
    /// Where cloudflared.exe is, if anywhere.
    pub cloudflared: Option<String>,
    pub ngrok: Option<String>,
    /// ngrok has an authtoken (Settings or its own config).
    pub ngrok_token: bool,
    /// Shares started since Pilotlight opened (running, starting or crashed).
    pub shares: Vec<ShareInfo>,
}

/// One theme (see `themes`): every colour role filled in.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ThemeInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub author: String,
    pub light: bool,
    /// Role (`surface`, `card-hi`...) -> `#rrggbb`.
    pub colors: std::collections::BTreeMap<String, String>,
    /// Shipped with Pilotlight (not from the themes folder).
    pub builtin: bool,
    /// The file it came from, for the user's own.
    pub path: Option<String>,
    /// A file in the themes folder that takes a built-in's place.
    pub replaces_builtin: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ThemeError {
    pub file: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ThemesState {
    pub themes: Vec<ThemeInfo>,
    /// Files in the themes folder that are not valid themes.
    pub errors: Vec<ThemeError>,
    /// The themes folder (may not exist yet).
    pub dir: String,
}

/// What a Laravel site's .env says about Redis, and whether it can use Pilotlight's.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SiteRedis {
    /// Pilotlight's Redis is installed (in the stack's bin folder).
    pub installed: bool,
    pub running: bool,
    pub port: u16,
    pub has_env: bool,
    /// The site's PHP loads the redis extension.
    pub phpredis: bool,
    /// The predis package is in the site's vendor folder.
    pub predis: bool,
    /// REDIS_CLIENT as the app uses it (phpredis when unset).
    pub client: String,
    /// CACHE_STORE (or CACHE_DRIVER), SESSION_DRIVER, QUEUE_CONNECTION.
    pub cache: Option<String>,
    pub session: Option<String>,
    pub queue: Option<String>,
    /// REDIS_HOST and REDIS_PORT point at Pilotlight's Redis.
    pub points_here: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SiteRedisFix {
    pub state: SiteRedis,
    pub notes: Vec<String>,
}

/// A service's version was switched.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ServiceVersionReport {
    pub service: ServiceInfo,
    /// What happened to the user PATH (the user had put this tool on it), if anything.
    pub path: Option<String>,
}

/// Pilotlight's Node version was switched.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NodeVersionReport {
    pub setup: SetupState,
    pub path: Option<String>,
}

/// One thing a profile switch changes (or would change).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProfileChange {
    /// `php`, `node`, `webServer` or a service name.
    pub key: String,
    pub label: String,
    pub from: Option<String>,
    pub to: String,
}

/// A saved profile with what switching to it would do now.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProfileInfo {
    pub profile: crate::config::Profile,
    /// The stack is set up as this profile says (versions and web server).
    pub active: bool,
    pub changes: Vec<ProfileChange>,
    /// Why it cannot be switched to (a version is no longer installed...).
    pub problems: Vec<String>,
    /// Parts that are left out (a site process that was removed...).
    pub notes: Vec<String>,
}

/// Something a profile can start: a service or a site process.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProfileStartable {
    pub key: String,
    pub label: String,
    pub running: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProfilesState {
    pub profiles: Vec<ProfileInfo>,
    /// The stack as it is now, as a profile would save it (id and name empty).
    pub current: crate::config::Profile,
    /// Display names for the version keys (`php` -> `PHP`...).
    pub labels: std::collections::BTreeMap<String, String>,
    /// What "Save current" can tick to start.
    pub startable: Vec<ProfileStartable>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProfileReport {
    pub id: String,
    pub name: String,
    pub changes: Vec<ProfileChange>,
    pub stopped: Vec<String>,
    pub started: Vec<String>,
    pub backups: Vec<String>,
    /// User PATH changes (PHP always; MySQL and Node when the user had put them on PATH).
    pub path: Vec<String>,
    pub warnings: Vec<String>,
}

/// `profiles://switched`: a switch finished (from the UI or the tray).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProfileDone {
    pub ok: bool,
    pub name: String,
    pub report: Option<ProfileReport>,
    pub error: Option<CmdError>,
}

/// One dump in the backups folder.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DbBackupFile {
    pub file: String,
    pub path: String,
    /// The server it was dumped from (`.pg.sql` files are PostgreSQL's).
    pub engine: DbEngine,
    /// The database it creates.
    pub database: String,
    /// `manual`, `auto`, `beforeRestore` or `beforeDrop`.
    #[ts(type = "\"manual\" | \"auto\" | \"beforeRestore\" | \"beforeDrop\"")]
    pub kind: String,
    /// `YYYY-MM-DD HH:MM:SS` local, from the file name.
    pub taken: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResult {
    pub database: String,
    /// The dump of the database as it was before the restore.
    pub backup: Option<DbBackup>,
}

/// The Mail page: Mailpit, where each PHP's mail() goes, and each site's MAIL_* settings.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MailState {
    pub mailpit: MailpitInfo,
    pub php: Vec<PhpMail>,
    pub sites: Vec<SiteMail>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MailpitInfo {
    /// bin\mailpit\mailpit.exe exists and the service is configured.
    pub installed: bool,
    pub state: ServiceState,
    pub smtp_port: u16,
    pub inbox_url: String,
    /// From Mailpit's API; `None` when it did not answer.
    pub unread: Option<u32>,
    pub total: Option<u32>,
    pub recent: Vec<MailMessage>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
pub struct MailMessage {
    pub id: String,
    pub from: String,
    pub to: String,
    pub subject: String,
    /// RFC 3339, as Mailpit reports it.
    pub created: String,
    pub read: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhpMail {
    pub folder: String,
    pub version: String,
    /// The stack's selected PHP.
    pub stack: bool,
    pub has_ini: bool,
    /// Where mail() goes, in words.
    pub route: String,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SiteMail {
    pub site: String,
    pub domain: String,
    /// MAIL_MAILER (empty when unset).
    pub mailer: String,
    pub detail: String,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MailFixReport {
    pub state: MailState,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DbBackup {
    pub path: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NewSiteEnv {
    pub checks: Vec<NewSiteCheck>,
    /// The stack's PHP version, which the new site uses.
    pub php: Option<String>,
    pub tld: String,
    pub dir: String,
    pub scheme: String,
}

#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NewSiteRequest {
    pub name: String,
    /// "blank", "laravel", "react", "vue", "livewire", "wordpress", "symfony" or "composer".
    #[ts(
        type = "\"blank\" | \"laravel\" | \"react\" | \"vue\" | \"livewire\" | \"wordpress\" | \"symfony\" | \"composer\""
    )]
    pub template: String,
    /// "sqlite" or "mysql" (Laravel only).
    #[ts(type = "\"sqlite\" | \"mysql\" | \"pgsql\"")]
    pub database: String,
    /// npm install + build for plain Laravel (the starter kits always build).
    pub build_assets: bool,
    /// For "composer": `vendor/package` or `vendor/package:constraint`.
    #[serde(default)]
    pub package: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NewSiteProgress {
    pub step: Option<String>,
    pub line: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NewSiteReport {
    pub name: String,
    pub domain: String,
    pub path: String,
    pub warnings: Vec<String>,
    /// What to do next, when the site needs a step in the browser (WordPress's install).
    pub note: Option<String>,
    pub millis: u64,
}
// ---- actions ------------------------------------------------------------------------------

/// One action for the Actions page. `def` keeps the TOML (snake_case) field names.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ActionInfo {
    pub id: String,
    /// `None` when the file does not parse (see `error`).
    pub def: Option<crate::actions::ActionDef>,
    /// "builtin", "user", or "override" (a user file replacing a built-in).
    #[ts(type = "\"builtin\" | \"user\" | \"override\"")]
    pub source: String,
    pub path: Option<String>,
    pub hidden: bool,
    pub error: Option<String>,
    /// Validation problems; an action with any is not offered.
    pub problems: Vec<String>,
}

/// An action as offered for one site / service / globally.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ActionOffer {
    pub id: String,
    pub label: String,
    pub description: String,
    pub group: String,
    pub pinned: bool,
    /// The confirmation question, placeholders filled in.
    pub confirm: Option<String>,
    pub inputs: Vec<crate::actions::Input>,
    /// Step titles, placeholders filled in.
    pub steps: Vec<String>,
    pub available: bool,
    /// Why it cannot run here.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ActionProgress {
    pub run_id: String,
    pub step: Option<usize>,
    /// "running", "ok", "failed" or "skipped".
    #[ts(type = "\"pending\" | \"running\" | \"ok\" | \"failed\" | \"skipped\" | null")]
    pub status: Option<String>,
    pub line: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StepReport {
    pub title: String,
    /// "ok", "failed", "skipped" or "pending".
    #[ts(type = "\"pending\" | \"running\" | \"ok\" | \"failed\" | \"skipped\"")]
    pub status: String,
    pub reason: Option<String>,
    pub millis: u64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ActionRunReport {
    pub run_id: String,
    pub action_id: String,
    pub label: String,
    pub ok: bool,
    pub cancelled: bool,
    pub steps: Vec<StepReport>,
    pub log: String,
    pub millis: u64,
}
// ---- setup / installs -------------------------------------------------------------------------

/// Everything the Setup page can check for and install.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Php,
    Apache,
    Nginx,
    Mysql,
    Mariadb,
    Postgresql,
    Mailpit,
    Cloudflared,
    Redis,
    Memcached,
    Composer,
    Node,
    Nvm,
    Git,
    Vcredist,
    Heidisql,
    Adminer,
    Dbeaver,
}

/// Where a tool found on PATH comes from.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PathTool {
    pub path: String,
    /// `node -v` and friends; `None` when it would not run.
    pub version: Option<String>,
    /// `nvm` when the exe sits under nvm's folders, `pilotlight` when under the stack root, else `path`.
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum ToolHealth {
    /// Present and usable.
    Ok,
    /// Needed by the stack and not there.
    Missing,
    /// Not there, but nothing needs it.
    Optional,
    /// There, with a problem (`note` says what).
    Warn,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatus {
    pub tool: Tool,
    pub label: String,
    /// One line on what it is for.
    pub purpose: String,
    pub health: ToolHealth,
    /// Version folders under the stack root (newest first), or the single install for unversioned tools.
    pub installed: Vec<String>,
    /// The folder Pilotlight uses, when it picks one.
    pub selected: Option<String>,
    /// Version folders Setup offers to delete: every installed one but the one in use.
    pub removable: Vec<String>,
    /// The copy a new terminal would run.
    pub on_path: Option<PathTool>,
    /// A hint or problem, shown under the row.
    pub note: Option<String>,
    /// `download` (into the stack root), `winget`, or `none`.
    #[ts(type = "\"download\" | \"winget\" | \"none\"")]
    pub install: String,
    /// "Add to PATH" makes sense: Pilotlight's copy is installed and a new terminal would not find it.
    pub can_add_to_path: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SetupState {
    pub root: String,
    pub root_valid: bool,
    pub mode: Mode,
    /// Proposed stack folder when none is set yet.
    pub suggested_root: String,
    pub tools: Vec<ToolStatus>,
    /// `auto`, `system` or `pilotlight`.
    #[ts(type = "\"auto\" | \"system\" | \"pilotlight\"")]
    pub node_source: String,
    /// The Node folder Pilotlight-started processes use, if any (`None` = whatever PATH has).
    pub node_effective: Option<String>,
    pub winget: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AvailableVersion {
    pub tool: Tool,
    pub version: String,
    pub label: String,
    pub folder: String,
    pub size: Option<u64>,
    /// LTS (Node, MariaDB, MySQL 8.4) or the recommended pick.
    pub recommended: bool,
    pub installed: bool,
    pub note: Option<String>,
    /// The download's checksum is published and will be checked. Without one Pilotlight can only rely
    /// on HTTPS, and Setup marks the version as unverified.
    pub verified: bool,
}

/// A newer release of something the stack has (Setup's "available" badge).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ToolUpdate {
    /// `mariadb` for a MariaDB release shown on the MySQL row.
    pub tool: Tool,
    /// The newest installed version on that line.
    pub current: String,
    pub version: String,
    pub label: String,
    /// Replaces the single copy (with a backup) instead of installing next to it.
    pub in_place: bool,
}

/// The CA bundle check (`etc\ssl\cacert.pem`).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CacertStatus {
    pub path: String,
    pub exists: bool,
    /// Unix seconds of the last successful check, if any.
    pub checked_at: Option<u64>,
    /// What the check did this time, when it ran (`None` = not due).
    pub message: Option<String>,
    /// The old file, when the check replaced it.
    pub backup: Option<String>,
}

/// A certificate the user added to PHP's CA bundle (`etc\ssl\custom\*.pem`).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CustomCert {
    /// File name in the custom folder.
    pub file: String,
    pub subject: String,
    pub issuer: String,
    /// Unix seconds; `None` when the file would not parse.
    pub not_after: Option<i64>,
    /// SHA-256 of the DER, upper-case hex with colons.
    pub sha256: String,
    pub expired: bool,
}

/// The Certificates page: PHP's CA bundle, curl.se's part of it and the certificates added here.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CertificatesState {
    pub root_valid: bool,
    /// `etc\ssl\cacert.pem`, the file php.ini points at.
    pub path: String,
    pub exists: bool,
    /// Certificates in the bundle, curl.se's and yours.
    pub total: u32,
    /// curl.se's copy (`etc\ssl\cacert-upstream.pem`).
    pub upstream_path: String,
    pub upstream_count: u32,
    /// "Certificate data from Mozilla as of" in curl.se's header.
    pub upstream_date: Option<String>,
    /// Unix seconds of the last check against curl.se.
    pub checked_at: Option<u64>,
    /// `etc\ssl\custom`.
    pub custom_dir: String,
    pub custom: Vec<CustomCert>,
    /// Subject of Pilotlight's local site CA, when one exists.
    pub site_ca: Option<String>,
    /// That CA is in the bundle, so PHP trusts `https://<site>.<tld>`.
    pub site_ca_included: bool,
}

/// What adding certificates did.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CertAddReport {
    /// Subjects of the certificates added.
    pub added: Vec<String>,
    /// Why others were not (already there, not a CA...).
    pub skipped: Vec<String>,
    pub state: CertificatesState,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgress {
    pub tool: Tool,
    /// `download`, `verify`, `extract`, `setup` or `run`.
    #[ts(type = "\"download\" | \"verify\" | \"extract\" | \"setup\" | \"run\"")]
    pub phase: String,
    pub done: u64,
    pub total: Option<u64>,
    pub line: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstallReport {
    pub tool: Tool,
    pub version: String,
    /// Where it went (folder or file); empty for winget installs.
    pub path: String,
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
    /// False when the download had no published checksum (it relied on HTTPS alone), so the
    /// success toast can say "unverified" as Setup's list does. True for zips and winget.
    pub verified: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WebServerReport {
    pub state: SitesState,
    pub warnings: Vec<String>,
}

// ---- schedules --------------------------------------------------------------------------------

/// One finished run of a schedule (kept, the last 50, in `logs\schedules\<id>.runs.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    /// Unix ms.
    pub started: i64,
    pub millis: u64,
    /// `ok`, `failed`, `timeout` or `cancelled`.
    #[ts(type = "\"ok\" | \"failed\" | \"timeout\" | \"cancelled\"")]
    pub outcome: String,
    pub code: Option<i32>,
    /// The first error line of the output (or why it could not run).
    pub error: Option<String>,
    /// `schedule`, `manual` or `catch-up`.
    #[ts(type = "\"schedule\" | \"manual\" | \"catch-up\"")]
    pub trigger: String,
}

impl RunRecord {
    pub fn ok(&self) -> bool {
        self.outcome == "ok"
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleInfo {
    pub def: crate::schedule::ScheduleDef,
    /// "Every 5 minutes", "Daily at 03:00".
    pub description: String,
    /// Where it runs: a site's domain, a service's label, or "Pilotlight".
    pub place: String,
    /// The command line, or "Back up all databases (action)".
    pub what: String,
    /// The next few runs (Unix ms); empty when paused or broken.
    pub next_runs: Vec<i64>,
    /// Unix ms the current run started, if one is going.
    pub running_since: Option<i64>,
    pub last: Option<RunRecord>,
    /// The last finished run failed.
    pub failing: bool,
    /// Runs skipped since Pilotlight started because the previous one was still going.
    pub skipped: u64,
    /// Why it cannot run now (site gone, action missing...).
    pub problem: Option<String>,
    /// The timeout that applies (the set one, or the default).
    pub timeout_secs: u32,
    pub log: LogSource,
}

/// A job line of Laragon's `cronical.dat`.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CronicalJob {
    pub line: u32,
    pub expr: String,
    pub command: String,
    pub description: String,
    /// Why it cannot be imported.
    pub error: Option<String>,
    /// A schedule with this expression and command exists already.
    pub imported: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CronicalState {
    pub path: String,
    pub jobs: Vec<CronicalJob>,
    /// Cronical.exe from this Laragon is running (jobs would run twice).
    pub running: bool,
    /// It runs as a Windows service (Pilotlight cannot stop that for you).
    pub service: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SchedulesState {
    pub schedules: Vec<ScheduleInfo>,
    /// Laragon mode with a cronical.dat.
    pub cronical: Option<CronicalState>,
}

/// What a `when` means, for the editor.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WhenPreview {
    pub description: String,
    pub next_runs: Vec<i64>,
    pub error: Option<String>,
    pub default_timeout_secs: u32,
}

/// A schedule offered for a site (Laravel scheduler), with its preflight.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SchedulePreset {
    pub id: String,
    pub label: String,
    pub explain: String,
    pub def: crate::schedule::ScheduleDef,
    pub available: bool,
    pub reason: Option<String>,
}

/// A schedule started or stopped failing (`schedules://alert`).
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleAlert {
    pub id: String,
    pub label: String,
    pub ok: bool,
    pub message: String,
}

// ---- PHP pool (Nginx) -------------------------------------------------------------------------

/// One PHP version in the pool: an Nginx upstream and the php-cgi ports behind it.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhpPoolGroup {
    pub upstream: String,
    pub folder: String,
    pub ports: Vec<u16>,
    /// The stack's PHP (every site that is not pinned).
    pub main: bool,
    /// A pin to the stack's own PHP: uses the main processes.
    pub shared: bool,
    /// Sites pinned to this folder.
    pub sites: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PhpPoolState {
    pub processes: u32,
    /// `PHP_FCGI_MAX_REQUESTS` (0 = unlimited).
    pub max_requests: u32,
    pub min_processes: u32,
    pub max_processes: u32,
    /// Never used for PHP (Xdebug's default port).
    pub xdebug_port: u16,
    /// The sites are served by Nginx (the pool only runs then).
    pub nginx: bool,
    pub state: ServiceState,
    pub groups: Vec<PhpPoolGroup>,
}

// ---- config files ---------------------------------------------------------------------------

/// A config file Pilotlight can edit, with the check it runs before a restart.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigFile {
    pub id: String,
    pub label: String,
    /// The service that reads it (restarted after a save when it runs).
    pub service: String,
    pub service_label: String,
    pub path: String,
    pub exists: bool,
    /// The syntax check run before anything restarts, e.g. `httpd -t`; none for some files.
    pub check: Option<String>,
    pub running: bool,
    /// httpd.conf: the Modules tab applies.
    pub modules: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigText {
    pub file: ConfigFile,
    pub text: String,
    /// Last write time (ms), echoed back on save to catch edits made elsewhere.
    pub modified: u64,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSaveReport {
    pub file: ConfigFile,
    /// Where the previous version went.
    pub backup: Option<String>,
    /// What the syntax check said (when there is one).
    pub check_output: Option<String>,
    pub restarted: bool,
    pub changed: bool,
    pub text: String,
    pub modified: u64,
}

/// Every version of one file in the backups folder.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BackupGroup {
    pub path: String,
    /// The file name alone.
    pub label: String,
    /// The file is still there; restoring brings back one that isn't.
    pub exists: bool,
    /// Newest first.
    pub versions: Vec<BackupVersion>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BackupVersion {
    pub id: String,
    pub ms: u64,
    pub size: u64,
    /// Finishes the sentence "Before ..."; none for backups made before 0.50.0.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BackupList {
    /// The most recently changed file first.
    pub groups: Vec<BackupGroup>,
    /// Backups older than the index: nothing says where they came from.
    pub unknown: u32,
    pub folder: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DiffKind {
    Same,
    /// In the file now; restoring takes it out.
    Removed,
    /// In the backup; restoring puts it back.
    Added,
    /// Unchanged lines left out (`count` of them).
    Gap,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DiffRow {
    pub kind: DiffKind,
    pub text: String,
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BackupDiff {
    pub rows: Vec<DiffRow>,
    pub added: u32,
    pub removed: u32,
    /// The file already has exactly the backup's content.
    pub identical: bool,
    /// One has CRLF line endings and the other LF.
    pub line_endings_differ: bool,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RestoreReport {
    pub path: String,
    pub changed: bool,
    /// Where the replaced version went.
    pub backup: Option<String>,
    /// The service restarted to load it.
    pub restarted: Option<String>,
    /// What the syntax check said (when there is one).
    pub check_output: Option<String>,
}

/// One `LoadModule` line of httpd.conf.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ApacheModule {
    pub name: String,
    /// The module file as written (`modules/mod_rewrite.so`).
    pub file: String,
    pub enabled: bool,
    /// Whether that file exists (`None`: the path uses a variable Pilotlight does not expand).
    pub exists: Option<bool>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ApacheModules {
    pub file: ConfigFile,
    pub modules: Vec<ApacheModule>,
}

// ---- doctor ------------------------------------------------------------------------------------

/// Worst last, so checks sort by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum DoctorLevel {
    Ok,
    Warning,
    Problem,
}

/// In the order the Doctor page shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum DoctorGroup {
    Stack,
    Php,
    Network,
    Sites,
}

/// What the page offers next to a finding: an existing command, or the page to sort it out on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DoctorFix {
    /// Go to a page of the app.
    Open {
        view: String,
    },
    /// Open the log of a service (or `pilotlight`).
    Logs {
        group: String,
    },
    OpenFolder {
        path: String,
    },
    /// Stop a Windows service that holds a port `label` needs.
    StopOsService {
        name: String,
        label: String,
    },
    ApplySites,
    TrustCa,
    SwitchPhp {
        folder: String,
    },
    CreatePhpIni {
        folder: String,
        template: String,
    },
    PhpExtensions {
        folder: String,
        names: Vec<String>,
    },
    StartDatabase {
        engine: DbEngine,
    },
    SiteDatabase {
        site: String,
    },
    SiteMail {
        site: String,
    },
    AppUrl {
        site: String,
    },
    GenerateAppKey {
        site: String,
    },
    RunAction {
        id: String,
        site: String,
    },
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DoctorCheck {
    /// Stable between runs, such as `site:blog:key`.
    pub id: String,
    pub group: DoctorGroup,
    pub level: DoctorLevel,
    pub title: String,
    pub detail: String,
    pub fix: Option<DoctorFix>,
}

/// The Doctor page.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub checks: Vec<DoctorCheck>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn port_status_is_internally_tagged() {
        let owner = ProcessRef {
            pid: 7,
            name: "mysqld.exe".into(),
            exe: None,
            service: Some("MySQL80".into()),
        };
        let v = serde_json::to_value(PortStatus::Conflict { port: 3306, owner }).unwrap();
        assert_eq!(
            v,
            json!({ "kind": "conflict", "port": 3306, "owner": { "pid": 7, "name": "mysqld.exe", "exe": null, "service": "MySQL80" } })
        );
        assert_eq!(
            serde_json::to_value(PortStatus::Free { port: 80 }).unwrap(),
            json!({ "kind": "free", "port": 80 })
        );
    }

    #[test]
    fn camel_case_and_lowercase_enums() {
        let s = ServiceStatus {
            name: "a".into(),
            state: ServiceState::Running,
            pid: Some(1),
            started_at: Some(2),
            last_error: None,
        };
        let v = serde_json::to_value(s).unwrap();
        assert_eq!(v["startedAt"], 2);
        assert_eq!(v["state"], "running");
        assert_eq!(
            serde_json::to_value(PhpStep::Hooks).unwrap(),
            json!("hooks")
        );
        assert_eq!(
            serde_json::to_value(Mode::Standalone).unwrap(),
            json!("standalone")
        );
    }
}
