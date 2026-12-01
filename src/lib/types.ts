// Mirrors src-tauri/src/types.rs and error.rs exactly: change both together.

export type ServiceState = 'stopped' | 'starting' | 'running' | 'stopping' | 'crashed' | 'external';
export type HealthKind = 'tcp' | 'http' | 'process';
export type CmdErrorKind =
  | 'laragonRunning'
  | 'portInUse'
  | 'notFound'
  | 'manifest'
  | 'io'
  | 'win32'
  | 'invalid'
  | 'busy'
  | 'cancelled';
export interface CmdError {
  kind: CmdErrorKind;
  message: string;
}

export type Mode = 'laragon' | 'standalone';

export interface AppConfig {
  root: string;
  rootValid: boolean;
  mode: Mode;
  /** Chosen version folder per service name, e.g. { php: "php-8.3.6-nts-Win32-vs16-x64" }. */
  versions: Record<string, string>;
  /** PILOTLIGHT_HOME: folder holding pilotlight.json, services, scripts, templates, backups, logs, webview. */
  home: string;
  /** True when the exe folder was not writable and %LOCALAPPDATA%\Pilotlight is used instead. */
  homeFallback: boolean;
  servicesDir: string;
  scriptsDir: string;
  actionsDir: string;
  logsDir: string;
  backupsDir: string;
  prefs: Prefs;
}

/** `prefs` in pilotlight.json (Settings). */
export interface Prefs {
  /** The window close button hides Pilotlight to the tray (true) or quits it (false). */
  closeToTray: boolean;
  /** On quit, also kill orphan stack processes under the root (PATH untouched). */
  killStackOnQuit: boolean;
  /** A theme id from src/lib/themes.ts. */
  theme: string;
  /** Backend-owned: the one-time tray notification was shown. Sent back unchanged. */
  trayHintShown: boolean;
  /** Sites are http://<folder>.<sitesTld>. */
  sitesTld: string;
  /** Folder whose subfolders are sites; empty = {root}\www. */
  sitesDir: string;
  /** Sites also answer on https:// (managed from the Sites page). */
  sitesHttps: boolean;
  /** "Open terminal" program. */
  terminal: 'powershell' | 'pwsh' | 'cmd';
  /** Windows notification when a running service crashes while Pilotlight is hidden. */
  notifyCrash: boolean;
  /** Start every enabled service when Pilotlight opens. */
  startOnLaunch: boolean;
  /** Start Pilotlight (hidden in the tray) when signing in to Windows. */
  launchAtLogin: boolean;
  /** Quitting leaves services running; the next Pilotlight takes them over. */
  keepServicesOnExit: boolean;
  /** MySQL login the new site wizard uses and writes to .env. */
  mysqlUser: string;
  /** Password for mysqlUser; empty = none. */
  mysqlPassword: string;
  /** Node for Pilotlight's terminals and site processes: PATH/nvm when present (auto), always PATH, or Pilotlight's own. */
  nodeSource: NodeSource;
  /** Which web server serves the sites; changed through setWebServer. */
  webServer: WebServer;
  /** How many past notifications the history panel keeps; 0 = none (max 5000). */
  notifyHistory: number;
  /** Automatic database backups keep this many per database. */
  dbBackupKeep: number;
  /** ngrok's authtoken for sharing (empty: ngrok's own ngrok.yml). */
  ngrokAuthtoken: string;
  /** php-cgi processes per PHP version behind Nginx; set through `setPhpPool`. */
  phpProcesses: number;
  /** PHP_FCGI_MAX_REQUESTS for them (0 = never); set through `setPhpPool`. */
  phpMaxRequests: number;
  /** Look for a newer Pilotlight a few seconds after start-up and then daily. */
  checkForUpdates: boolean;
}

export type WebServer = 'apache' | 'nginx';

export type NodeSource = 'auto' | 'system' | 'pilotlight';
export interface CrashNotice {
  name: string;
  label: string;
  error: string | null;
}

/** id = "<service>:<logId>"; "<service>:console" is always present. */
export interface LogSource {
  id: string;
  label: string;
  path: string;
}
export interface ServiceInfo {
  name: string;
  label: string;
  enabled: boolean;
  order: number;
  version: string | null;
  /** Discovered version folders. */
  versions: string[];
  bin: string | null;
  mainConfig: string | null;
  /** Link for the card (http://localhost...) and its text. */
  openUrl: string | null;
  openLabel: string | null;
  port: number | null;
  extraPorts: number[];
  health: HealthKind;
  logs: LogSource[];
  manifestPath: string;
  error: string | null;
}
export interface ServiceStatus {
  name: string;
  state: ServiceState;
  pid: number | null;
  /** unix ms */
  startedAt: number | null;
  lastError: string | null;
}
export interface ProcessRef {
  pid: number;
  name: string;
  exe: string | null;
  /** Windows service name hosting this PID, if any. */
  service: string | null;
}
export type PortStatus =
  | { kind: 'free'; port: number }
  | { kind: 'ours'; port: number; pid: number }
  | { kind: 'conflict'; port: number; owner: ProcessRef };
export interface ServiceSample {
  name: string;
  state: ServiceState;
  pids: number[];
  /** % of the whole machine */
  cpu: number;
  memBytes: number;
  uptimeSecs: number | null;
  ports: PortStatus[];
}
export interface MonitorTick {
  ts: number;
  laragonRunning: boolean;
  cpuCount: number;
  services: ServiceSample[];
  totalCpu: number;
  totalMemBytes: number;
}
export interface ActionResult {
  name: string;
  ok: boolean;
  error: CmdError | null;
}
export interface ActionReport {
  results: ActionResult[];
}
export interface PhpVersion {
  folder: string;
  version: string;
  path: string;
  hasCgi: boolean;
  /** php.ini exists in the folder. */
  hasIni: boolean;
}
export interface Site {
  name: string;
  domain: string;
  path: string;
  docRoot: string;
  laravel: boolean;
  /** storage\logs\*.log for Laravel sites, newest first. */
  logs: LogSource[];
  /** Apache has a current vhost for it. */
  vhost: boolean;
  /** The hosts file maps the domain. */
  hosts: boolean;
  /** PHP folder this site is pinned to (null: the stack's PHP). */
  php: string | null;
  procs: SiteProc[];
  /** APP_URL from the site's .env (Laravel). */
  appUrl: string | null;
  /** APP_URL points at this site's domain. */
  appUrlOk: boolean;
}
export interface ArtisanResult {
  command: string;
  ok: boolean;
  code: number | null;
  output: string;
  millis: number;
}
export interface SiteProc {
  id: string;
  label: string;
  command: string;
  withStartAll: boolean;
  /** Supervisor key (site:<site>:<id>): its status is in the services' statuses. */
  key: string;
  log: LogSource;
}
export interface SitesState {
  /** Sites also answer on https:// (Pilotlight's local CA). */
  https: boolean;
  /** With HTTPS on: whether Windows trusts Pilotlight's CA for this user. */
  caTrusted: boolean | null;
  tld: string;
  dir: string;
  dirExists: boolean;
  vhostDir: string;
  pending: number;
  hostsMissing: string[];
  include: ApacheIncludeStatus | null;
  /** The active web server has a manifest (named for history). */
  hasApache: boolean;
  webServer: WebServer;
  /** An Nginx version is installed. */
  hasNginx: boolean;
  /** An Apache version is installed. */
  hasApacheServer: boolean;
  sites: Site[];
  /** Links in the sites folder that lead nowhere (target moved or deleted): not served. */
  broken: BrokenSite[];
}
/** A junction or symbolic link in the sites folder that Pilotlight can't follow. */
export interface BrokenSite {
  /** The link's name in the sites folder. */
  folder: string;
  path: string;
  /** Where it points, when that can be read. */
  target: string | null;
  /** What is wrong and what to do about it. */
  reason: string;
}
export interface SitesApplyReport {
  written: number;
  removed: number;
  hostsUpdated: boolean;
  apacheRestarted: boolean;
  warnings: string[];
  state: SitesState;
}
export interface PhpExtension {
  name: string;
  enabled: boolean;
  /** ext\php_<name>.dll exists (false: enabled in php.ini but the DLL is missing). */
  available: boolean;
  /** Loaded with zend_extension= (opcache, xdebug). */
  zend: boolean;
}
export interface PhpIniInfo {
  folder: string;
  path: string;
  exists: boolean;
  /** "development" and/or "production". */
  templates: string[];
  extensions: PhpExtension[];
}
export interface HookVersion {
  file: string;
  version: string | null;
}
export interface PhpState {
  versions: PhpVersion[];
  /** config.versions.php */
  selected: string | null;
  /** laragon.ini [php] Version; null in standalone mode. */
  iniVersion: string | null;
  hookVersions: HookVersion[];
  pathVersions: string[];
}
export interface PhpSwitchReport {
  from: string | null;
  to: string;
  stopped: string[];
  killed: ProcessRef[];
  pathRemoved: string[];
  pathAdded: string;
  backups: string[];
  restarted: string[];
  warnings: string[];
}
export type PhpStep = 'stopping' | 'killing' | 'path' | 'hooks' | 'config' | 'restarting' | 'done';
export interface PhpProgress {
  step: PhpStep;
  detail: string | null;
}
export interface PhpDone {
  ok: boolean;
  report: PhpSwitchReport | null;
  error: CmdError | null;
}
export interface NukePreview {
  targets: ProcessRef[];
  skipped: ProcessRef[];
  pathEntries: string[];
}
export interface NukeFailure {
  process: ProcessRef;
  error: string;
}
export interface NukeReport {
  /** Services Pilotlight was running and stopped first. */
  stopped: string[];
  killed: ProcessRef[];
  failed: NukeFailure[];
  skipped: ProcessRef[];
  pathRemoved: string[];
  pathBackup: string | null;
}
export interface LogChunk {
  path: string;
  exists: boolean;
  offset: number;
  size: number;
  text: string;
  reset: boolean;
}
export interface ScriptInfo {
  name: string;
  path: string;
  description: string | null;
}
export interface ScriptResult {
  name: string;
  exitCode: number | null;
  timedOut: boolean;
  output: string;
  durationMs: number;
  logPath: string;
}
export interface ApacheIncludeStatus {
  mainConfig: string | null;
  includePath: string;
  included: boolean;
}

// ---- new site ----

export type NewSiteTemplate = 'blank' | 'laravel' | 'react' | 'vue' | 'livewire' | 'wordpress' | 'symfony' | 'composer';
export type NewSiteDatabase = 'sqlite' | 'mysql' | 'pgsql';

export type NewSiteFix =
  | { kind: 'enableExtension'; folder: string; name: string }
  | { kind: 'createPhpIni'; folder: string }
  | { kind: 'mysqlLogin'; user: string }
  | { kind: 'startMysql' }
  | { kind: 'startPostgres' };

export type DbServerState = 'noServer' | 'stopped' | 'unreachable' | 'login' | 'ok';

export interface DbServer {
  state: DbServerState;
  detail: string;
  port: number;
  user: string;
  /** "MariaDB 12.3.3", "MySQL 8.3.0" or "PostgreSQL 18.7" once it answered. */
  version: string | null;
  /** It answers, but Pilotlight's own service is not running: another server owns the port. */
  external: boolean;
  heidisql: boolean;
  canDump: boolean;
}

export interface DbInfo {
  name: string;
  tables: number;
  bytes: number;
  system: boolean;
  /** Domains of the sites whose .env names this database. */
  sites: string[];
}

export interface SiteDb {
  site: string;
  domain: string;
  database: string;
  exists: boolean;
  problem: string | null;
}

/** Which database server: MySQL/MariaDB or PostgreSQL. */
export type DbEngine = 'mysql' | 'postgresql';

export interface DatabasesState {
  /** The server this state describes. */
  engine: DbEngine;
  /** The servers the stack has, MySQL first. */
  engines: DbEngine[];
  server: DbServer;
  databases: DbInfo[];
  sites: SiteDb[];
  backupsDir: string;
  /** This server's backups, newest first. */
  backups: DbBackupFile[];
  backupKeep: number;
  /** Database tools Pilotlight can open on this server. */
  tools: DbTools;
}

/** The database tools on this PC (Setup installs them). */
export interface DbTools {
  /** Adminer is installed and served here (http://adminer.test/). */
  adminer: string | null;
  /** Why Adminer cannot open yet. */
  adminerProblem: string | null;
  /** What fixes adminerProblem: Apply on the Sites page, or start the web server. */
  adminerFix: 'apply' | 'start' | null;
  /** The service that serves the sites. */
  webServer: string;
  dbeaver: boolean;
}

export type ShareProvider = 'cloudflared' | 'ngrok';

export interface ShareCheck {
  id: string;
  level: 'ok' | 'warn' | 'fail';
  label: string;
  detail: string;
  fix: 'trustProxies' | null;
}

export interface ShareInfo {
  site: string;
  domain: string;
  provider: ShareProvider;
  label: string;
  state: ServiceState;
  url: string | null;
  /** Connected, so the address answers (DNS may still take a moment). */
  ready: boolean;
  error: string | null;
  startedAt: number | null;
  log: LogSource;
}

export interface SharesState {
  cloudflared: string | null;
  ngrok: string | null;
  ngrokToken: boolean;
  shares: ShareInfo[];
}

/** One theme: every colour role filled in (see src-tauri/src/themes.rs for the file format). */
export interface ThemeInfo {
  id: string;
  name: string;
  description: string;
  author: string;
  light: boolean;
  /** Role (`surface`, `card-hi`...) -> `#rrggbb`. */
  colors: Record<string, string>;
  /** Shipped with Pilotlight (not from the themes folder). */
  builtin: boolean;
  /** The file it came from, for the user's own. */
  path: string | null;
  /** A file in the themes folder that takes a built-in's place. */
  replacesBuiltin: boolean;
}

export interface ThemeError {
  file: string;
  error: string;
}

export interface ThemesState {
  themes: ThemeInfo[];
  errors: ThemeError[];
  dir: string;
}

/** What a Laravel site's .env says about Redis, and whether it can use Pilotlight's. */
export interface SiteRedis {
  installed: boolean;
  running: boolean;
  port: number;
  hasEnv: boolean;
  /** The site's PHP loads the redis extension. */
  phpredis: boolean;
  /** The predis package is in the site's vendor folder. */
  predis: boolean;
  /** REDIS_CLIENT as the app uses it (phpredis when unset). */
  client: string;
  cache: string | null;
  session: string | null;
  queue: string | null;
  /** REDIS_HOST and REDIS_PORT point at Pilotlight's Redis. */
  pointsHere: boolean;
}

export interface SiteRedisFix {
  state: SiteRedis;
  notes: string[];
}

/** A service's version was switched. */
export interface ServiceVersionReport {
  service: ServiceInfo;
  /** What happened to the user PATH (the user had put this tool on it), if anything. */
  path: string | null;
}

/** Pilotlight's Node version was switched. */
export interface NodeVersionReport {
  setup: SetupState;
  path: string | null;
}

/** A saved stack setup (pilotlight.json `profiles`). */
export interface Profile {
  id: string;
  name: string;
  /** `php`, `node` and service names -> version folder. */
  versions: Record<string, string>;
  webServer: WebServer;
  /** Services and site processes (`site:<site>:<id>`) started after the switch. */
  start: string[];
}

export interface ProfileChange {
  /** `php`, `node`, `webServer` or a service name. */
  key: string;
  label: string;
  from: string | null;
  to: string;
}

export interface ProfileInfo {
  profile: Profile;
  active: boolean;
  changes: ProfileChange[];
  problems: string[];
  notes: string[];
}

export interface ProfileStartable {
  key: string;
  label: string;
  running: boolean;
}

export interface ProfilesState {
  profiles: ProfileInfo[];
  current: Profile;
  labels: Record<string, string>;
  startable: ProfileStartable[];
}

export interface ProfileReport {
  id: string;
  name: string;
  changes: ProfileChange[];
  stopped: string[];
  started: string[];
  backups: string[];
  /** User PATH changes (PHP always; MySQL and Node when the user had put them on PATH). */
  path: string[];
  warnings: string[];
}

export interface ProfileDone {
  ok: boolean;
  name: string;
  report: ProfileReport | null;
  error: CmdError | null;
}

export type DbBackupKind = 'manual' | 'auto' | 'beforeRestore' | 'beforeDrop';

export interface DbBackupFile {
  file: string;
  path: string;
  /** The server it was dumped from (`.pg.sql` files are PostgreSQL's). */
  engine: DbEngine;
  database: string;
  kind: DbBackupKind;
  /** `YYYY-MM-DD HH:MM:SS`, local. */
  taken: string;
  bytes: number;
}

export interface RestoreResult {
  database: string;
  backup: DbBackup | null;
}

export interface MailMessage {
  id: string;
  from: string;
  to: string;
  subject: string;
  created: string;
  read: boolean;
}

export interface MailpitInfo {
  installed: boolean;
  state: ServiceState;
  smtpPort: number;
  inboxUrl: string;
  unread: number | null;
  total: number | null;
  recent: MailMessage[];
}

export interface PhpMail {
  folder: string;
  version: string;
  stack: boolean;
  hasIni: boolean;
  route: string;
  ok: boolean;
}

export interface SiteMail {
  site: string;
  domain: string;
  mailer: string;
  detail: string;
  ok: boolean;
}

export interface MailState {
  mailpit: MailpitInfo;
  php: PhpMail[];
  sites: SiteMail[];
}

export interface MailFixReport {
  state: MailState;
  notes: string[];
}

export interface DbBackup {
  path: string;
  bytes: number;
}

export interface NewSiteCheck {
  id: string;
  label: string;
  level: 'ok' | 'warn' | 'fail';
  detail: string;
  /** 'all' | 'php' | 'php82' | 'composer' | 'kit' | 'assets' | 'sqlite' | 'mysql' | 'wp' | 'wpdb' */
  gates: string[];
  fix: NewSiteFix | null;
}

export interface NewSiteEnv {
  checks: NewSiteCheck[];
  php: string | null;
  tld: string;
  dir: string;
  scheme: string;
}

export interface NewSiteRequest {
  name: string;
  template: NewSiteTemplate;
  database: NewSiteDatabase;
  buildAssets: boolean;
  /** For 'composer': vendor/package or vendor/package:constraint. */
  package: string | null;
}

export interface NewSiteProgress {
  step: string | null;
  line: string | null;
}

export interface NewSiteReport {
  name: string;
  domain: string;
  path: string;
  warnings: string[];
  note: string | null;
  millis: number;
}

// ---- actions (ActionDef keeps the TOML field names) ----

export type ActionScope = 'global' | 'site' | 'service';

export interface ActionInput {
  id: string;
  label: string;
  default?: string;
  placeholder?: string;
  choices?: string[];
  optional?: boolean;
}

export interface ActionExpect {
  exit?: number[];
  any_exit?: boolean;
  output_has?: string[];
  output_lacks?: string[];
  files?: string[];
  url?: string;
  port?: number;
  wait?: number;
}

export interface ActionStep {
  label?: string;
  run?: string;
  script?: string;
  service?: string;
  open?: string;
  cwd?: string;
  only_if?: string[];
  timeout?: number;
  on_fail?: 'stop' | 'continue';
  expect?: ActionExpect;
}

export interface ActionDef {
  label: string;
  description?: string;
  group?: string;
  scope: ActionScope;
  service?: string;
  when?: string[];
  confirm?: string;
  pinned?: boolean;
  inputs?: ActionInput[];
  steps: ActionStep[];
}

export interface ActionInfo {
  id: string;
  def: ActionDef | null;
  source: 'builtin' | 'user' | 'override';
  path: string | null;
  hidden: boolean;
  error: string | null;
  problems: string[];
}

export interface ActionOffer {
  id: string;
  label: string;
  description: string;
  group: string;
  pinned: boolean;
  confirm: string | null;
  inputs: ActionInput[];
  steps: string[];
  available: boolean;
  reason: string | null;
}

export type StepStatus = 'pending' | 'running' | 'ok' | 'failed' | 'skipped';

export interface ActionProgress {
  runId: string;
  step: number | null;
  status: StepStatus | null;
  line: string | null;
  reason: string | null;
}

export interface StepReport {
  title: string;
  status: StepStatus;
  reason: string | null;
  millis: number;
}

export interface ActionRunReport {
  runId: string;
  actionId: string;
  label: string;
  ok: boolean;
  cancelled: boolean;
  steps: StepReport[];
  log: string;
  millis: number;
}

export interface ActionTarget {
  site?: string | null;
  service?: string | null;
}

// ---- setup / installs ---------------------------------------------------------------------

export type Tool = 'php' | 'apache' | 'nginx' | 'mysql' | 'mariadb' | 'postgresql' | 'mailpit' | 'cloudflared' | 'redis' | 'memcached' | 'composer' | 'node' | 'nvm' | 'git' | 'vcredist' | 'heidisql' | 'adminer' | 'dbeaver';

export interface PathTool {
  path: string;
  version: string | null;
  /** nvm, pilotlight (under the stack root), path, or system (registry). */
  source: string;
}

export type ToolHealth = 'ok' | 'missing' | 'optional' | 'warn';

export interface ToolStatus {
  tool: Tool;
  label: string;
  purpose: string;
  health: ToolHealth;
  installed: string[];
  selected: string | null;
  onPath: PathTool | null;
  note: string | null;
  /** download, winget or none. */
  install: 'download' | 'winget' | 'none';
  canAddToPath: boolean;
}

export interface SetupState {
  root: string;
  rootValid: boolean;
  mode: Mode;
  suggestedRoot: string;
  tools: ToolStatus[];
  nodeSource: NodeSource;
  nodeEffective: string | null;
  winget: boolean;
}

export interface AvailableVersion {
  tool: Tool;
  version: string;
  label: string;
  folder: string;
  size: number | null;
  recommended: boolean;
  installed: boolean;
  note: string | null;
  /** The download's checksum is published and will be checked; without one only HTTPS vouches for it. */
  verified: boolean;
}

/** A newer release of something the stack has (Setup's "available" badge). */
export interface ToolUpdate {
  /** `mariadb` for a MariaDB release shown on the MySQL row. */
  tool: Tool;
  /** The newest installed version on that line. */
  current: string;
  version: string;
  label: string;
  /** Replaces the single copy (with a backup) instead of installing next to it. */
  inPlace: boolean;
}

/** The CA bundle check (`etc\ssl\cacert.pem`). */
export interface CacertStatus {
  path: string;
  exists: boolean;
  /** Unix seconds of the last successful check. */
  checkedAt: number | null;
  message: string | null;
  /** The old file, when the check replaced it. */
  backup: string | null;
}

export interface InstallProgress {
  tool: Tool;
  phase: 'download' | 'verify' | 'extract' | 'setup' | 'run';
  done: number;
  total: number | null;
  line: string | null;
}

export interface InstallReport {
  tool: Tool;
  version: string;
  path: string;
  notes: string[];
  warnings: string[];
}

export interface WebServerReport {
  state: SitesState;
  warnings: string[];
}

// ---- schedules --------------------------------------------------------------------------------

export type ScheduleRun =
  | { kind: 'command'; command: string }
  | { kind: 'action'; action: string; inputs?: Record<string, string> }
  /** Pilotlight's automatic database backups (id `db-backups`, turned on from the Databases page). */
  | { kind: 'dbBackups' };
export type ScheduleWhen = { kind: 'every'; seconds: number } | { kind: 'cron'; expr: string };
/** As kept in pilotlight.json; `id` is empty for a new one. */
export interface ScheduleDef {
  id: string;
  label: string;
  site?: string | null;
  service?: string | null;
  run: ScheduleRun;
  when: ScheduleWhen;
  paused: boolean;
  /** null: the interval, at least a minute, at most an hour. */
  timeoutSecs?: number | null;
  /** Run once as soon as Pilotlight can when a run was missed. */
  catchUp: boolean;
}
export type RunOutcome = 'ok' | 'failed' | 'timeout' | 'cancelled';
export interface RunRecord {
  /** Unix ms. */
  started: number;
  millis: number;
  outcome: RunOutcome;
  code: number | null;
  error: string | null;
  trigger: 'schedule' | 'manual' | 'catch-up';
}
export interface ScheduleInfo {
  def: ScheduleDef;
  description: string;
  place: string;
  what: string;
  /** Unix ms; empty when paused or broken. */
  nextRuns: number[];
  runningSince: number | null;
  last: RunRecord | null;
  failing: boolean;
  skipped: number;
  problem: string | null;
  timeoutSecs: number;
  log: LogSource;
}
export interface CronicalJob {
  line: number;
  expr: string;
  command: string;
  description: string;
  error: string | null;
  imported: boolean;
}
export interface CronicalState {
  path: string;
  jobs: CronicalJob[];
  running: boolean;
  service: string | null;
}
export interface SchedulesState {
  schedules: ScheduleInfo[];
  cronical: CronicalState | null;
}
export interface WhenPreview {
  description: string;
  nextRuns: number[];
  error: string | null;
  defaultTimeoutSecs: number;
}
export interface SchedulePreset {
  id: string;
  label: string;
  explain: string;
  def: ScheduleDef;
  available: boolean;
  reason: string | null;
}
export interface ScheduleAlert {
  id: string;
  label: string;
  ok: boolean;
  message: string;
}

// ---- PHP pool (Nginx) ----------------------------------------------------------------------------

export interface PhpPoolGroup {
  upstream: string;
  folder: string;
  ports: number[];
  /** The stack's PHP (every site that is not pinned). */
  main: boolean;
  /** A pin to the stack's own PHP: shares the main processes. */
  shared: boolean;
  sites: string[];
}

export interface PhpPoolState {
  processes: number;
  maxRequests: number;
  minProcesses: number;
  maxProcesses: number;
  xdebugPort: number;
  nginx: boolean;
  state: ServiceState;
  groups: PhpPoolGroup[];
}

// ---- config files --------------------------------------------------------------------------------

export interface ConfigFile {
  id: string;
  label: string;
  service: string;
  serviceLabel: string;
  path: string;
  exists: boolean;
  /** The syntax check run before a restart, e.g. `httpd -t`. */
  check: string | null;
  running: boolean;
  /** httpd.conf: the Modules tab applies. */
  modules: boolean;
}

export interface ConfigText {
  file: ConfigFile;
  text: string;
  modified: number;
}

export interface ConfigSaveReport {
  file: ConfigFile;
  backup: string | null;
  checkOutput: string | null;
  restarted: boolean;
  changed: boolean;
  text: string;
  modified: number;
}

export interface ApacheModule {
  name: string;
  file: string;
  enabled: boolean;
  /** null: the path uses a variable Pilotlight does not expand. */
  exists: boolean | null;
}

export interface ApacheModules {
  file: ConfigFile;
  modules: ApacheModule[];
}

/** A newer Pilotlight than the running one (`check_update`). */
export interface UpdateInfo {
  version: string;
  current: string;
  /** The GitHub release's notes. */
  notes: string | null;
}

/** `update://progress` while an update downloads. */
export interface UpdateProgress {
  downloaded: number;
  total: number | null;
}
