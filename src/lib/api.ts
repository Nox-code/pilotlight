import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  ActionDef,
  ActionInfo,
  ActionOffer,
  ActionProgress,
  ActionReport,
  ActionRunReport,
  ActionTarget,
  AvailableVersion,
  CacertStatus,
  CertAddReport,
  CertificatesState,
  DoctorReport,
  InstallProgress,
  ToolUpdate,
  InstallReport,
  SetupState,
  Tool,
  WebServer,
  WebServerReport,
  PhpPoolState,
  ConfigFile,
  ConfigText,
  ConfigSaveReport,
  ApacheModules,
  ApacheIncludeStatus,
  ArtisanResult,
  DatabasesState,
  DbEngine,
  MailFixReport,
  MailState,
  DbBackup,
  DbBackupFile,
  ShareCheck,
  ShareProvider,
  SharesState,
  ProfileDone,
  ThemesState,
  SiteRedis,
  SiteRedisFix,
  NodeVersionReport,
  ServiceVersionReport,
  ProfileReport,
  ProfilesState,
  RestoreResult,
  AppConfig,
  CmdError,
  CmdErrorKind,
  LogChunk,
  LogSource,
  NewSiteCheck,
  NewSiteEnv,
  NewSiteProgress,
  NewSiteReport,
  NewSiteRequest,
  MonitorTick,
  NukePreview,
  NukeReport,
  PhpDone,
  PhpProgress,
  CrashNotice,
  PhpIniInfo,
  SitesApplyReport,
  SitesState,
  PhpState,
  PhpSwitchReport,
  Prefs,
  ScriptInfo,
  ScriptResult,
  ServiceInfo,
  ServiceStatus,
  RunRecord,
  ScheduleAlert,
  ScheduleDef,
  SchedulePreset,
  SchedulesState,
  ScheduleWhen,
  UpdateInfo,
  UpdateProgress,
  WhenPreview,
} from './types';

const KINDS: readonly string[] = [
  'laragonRunning',
  'portInUse',
  'notFound',
  'manifest',
  'io',
  'win32',
  'invalid',
  'busy',
  'cancelled',
] satisfies CmdErrorKind[];

export function isCmdError(e: unknown): e is CmdError {
  if (typeof e !== 'object' || e === null) return false;
  const rec = e as Record<string, unknown>; // narrowing an unknown object, keys checked below
  return typeof rec.message === 'string' && typeof rec.kind === 'string' && KINDS.includes(rec.kind);
}

export function isBusyError(e: unknown): boolean {
  return isCmdError(e) && e.kind === 'busy';
}

export function errorMessage(e: unknown): string {
  if (isCmdError(e)) return e.message;
  if (e instanceof Error) return e.message;
  if (typeof e === 'string') return e;
  return 'Unknown error';
}

export const api = {
  frontendReady: () => invoke<null>('frontend_ready'),
  getConfig: () => invoke<AppConfig>('get_config'),
  setRoot: (root: string) => invoke<AppConfig>('set_root', { root }),
  /** Saves only the fields in `patch`; the backend merges them into what pilotlight.json holds. */
  setPrefs: (patch: Partial<Prefs>) => invoke<AppConfig>('set_prefs', { patch }),
  /** Restarts MySQL; saves root + the new password as the MySQL login. */
  resetMysqlRootPassword: (password: string) => invoke<AppConfig>('reset_mysql_root_password', { password }),
  listServices: () => invoke<ServiceInfo[]>('list_services'),
  getStatuses: () => invoke<ServiceStatus[]>('get_statuses'),
  startService: (name: string) => invoke<ServiceStatus>('start_service', { name }),
  stopService: (name: string) => invoke<ServiceStatus>('stop_service', { name }),
  restartService: (name: string) => invoke<ServiceStatus>('restart_service', { name }),
  phpPoolState: () => invoke<PhpPoolState>('php_pool_state'),
  setPhpPool: (processes: number, maxRequests: number) => invoke<PhpPoolState>('set_php_pool', { processes, maxRequests }),
  listConfigs: () => invoke<ConfigFile[]>('list_configs'),
  readConfig: (id: string) => invoke<ConfigText>('read_config', { id }),
  saveConfig: (id: string, text: string, modified: number) => invoke<ConfigSaveReport>('save_config', { id, text, modified }),
  apacheModules: () => invoke<ApacheModules>('apache_modules'),
  setApacheModule: (name: string, enabled: boolean) => invoke<ConfigSaveReport>('set_apache_module', { name, enabled }),
  startAll: () => invoke<ActionReport>('start_all'),
  stopAll: () => invoke<ActionReport>('stop_all'),
  restartAll: () => invoke<ActionReport>('restart_all'),
  setServiceVersion: (name: string, folder: string) => invoke<ServiceVersionReport>('set_service_version', { name, folder }),
  listPhpVersions: () => invoke<PhpState>('list_php_versions'),
  switchPhp: (folder: string) => invoke<PhpSwitchReport>('switch_php', { folder }),
  apacheUseFcgid: () => invoke<PhpState>('apache_use_fcgid'),
  listSites: () => invoke<SitesState>('list_sites'),
  applySites: () => invoke<SitesApplyReport>('apply_sites'),
  openSite: (name: string) => invoke<null>('open_site', { name }),
  setSitePhp: (name: string, folder: string | null) => invoke<SitesState>('set_site_php', { name, folder }),
  setSitesHttps: (on: boolean) => invoke<SitesState>('set_sites_https', { on }),
  setWebServer: (server: WebServer) => invoke<WebServerReport>('set_web_server', { server }),
  untrustPilotlightCa: () => invoke<SitesState>('untrust_pilotlight_ca'),
  runDoctor: () => invoke<DoctorReport>('run_doctor'),
  mailState: () => invoke<MailState>('mail_state'),
  mailUnread: () => invoke<number | null>('mail_unread'),
  fixPhpMail: (folders: string[] = []) => invoke<MailFixReport>('fix_php_mail', { folders }),
  fixSiteMail: (site: string) => invoke<MailFixReport>('fix_site_mail', { site }),
  listDatabases: (engine: DbEngine = 'mysql') => invoke<DatabasesState>('list_databases', { engine }),
  createDatabase: (engine: DbEngine, name: string) => invoke<DatabasesState>('create_database', { engine, name }),
  createSiteDatabase: (site: string) => invoke<string>('create_site_database', { site }),
  dropDatabase: (engine: DbEngine, name: string, confirm: string, backupFirst: boolean) =>
    invoke<DbBackup | null>('drop_database', { engine, name, confirm, backupFirst }),
  backupDatabase: (engine: DbEngine, name: string) => invoke<DbBackup>('backup_database', { engine, name }),
  restoreDatabaseBackup: (file: string, backupFirst: boolean) => invoke<RestoreResult>('restore_database_backup', { file, backupFirst }),
  deleteDatabaseBackup: (file: string) => invoke<DbBackupFile[]>('delete_database_backup', { file }),
  enableDatabaseBackups: () => invoke<SchedulesState>('enable_database_backups'),
  listShares: () => invoke<SharesState>('list_shares'),
  shareChecks: (site: string, provider: ShareProvider) => invoke<ShareCheck[]>('share_checks', { site, provider }),
  startShare: (site: string, provider: ShareProvider) => invoke<SharesState>('start_share', { site, provider }),
  stopShare: (site: string) => invoke<SharesState>('stop_share', { site }),
  fixShareTrustProxies: (site: string) => invoke<string>('fix_share_trust_proxies', { site }),
  qrSvg: (text: string) => invoke<string>('qr_svg', { text }),
  listThemes: () => invoke<ThemesState>('list_themes'),
  importTheme: () => invoke<string | null>('import_theme'),
  copyTheme: (id: string) => invoke<string>('copy_theme', { id }),
  enableService: (name: string) => invoke<void>('enable_service', { name }),
  siteRedis: (site: string) => invoke<SiteRedis>('site_redis', { site }),
  fixSiteRedis: (site: string, cache: boolean) => invoke<SiteRedisFix>('fix_site_redis', { site, cache }),
  listProfiles: () => invoke<ProfilesState>('list_profiles'),
  saveProfile: (id: string | null, name: string, start: string[]) => invoke<ProfilesState>('save_profile', { id, name, start }),
  renameProfile: (id: string, name: string) => invoke<ProfilesState>('rename_profile', { id, name }),
  deleteProfile: (id: string) => invoke<ProfilesState>('delete_profile', { id }),
  applyProfile: (id: string) => invoke<ProfileReport>('apply_profile', { id }),
  startDatabaseServer: (engine: DbEngine = 'mysql') => invoke<void>('start_database_server', { engine }),
  openHeidisql: (database: string | null = null) => invoke<void>('open_heidisql', { database }),
  openAdminer: (engine: DbEngine, database: string | null = null) => invoke<void>('open_adminer', { engine, database }),
  openDbeaver: (engine: DbEngine, database: string | null = null) => invoke<void>('open_dbeaver', { engine, database }),
  newSitePreflight: () => invoke<NewSiteEnv>('new_site_preflight'),
  checkSiteName: (name: string) => invoke<NewSiteCheck>('check_site_name', { name }),
  createSite: (request: NewSiteRequest) => invoke<NewSiteReport>('create_site', { request }),
  cancelNewSite: () => invoke<null>('cancel_new_site'),
  listActions: () => invoke<ActionInfo[]>('list_actions'),
  actionOffers: (target: ActionTarget = {}) =>
    invoke<ActionOffer[]>('action_offers', { site: target.site ?? null, service: target.service ?? null }),
  siteActionOffers: () => invoke<[string, ActionOffer[]][]>('site_action_offers'),
  saveAction: (id: string, def: ActionDef, previous: string | null) => invoke<ActionInfo[]>('save_action', { id, def, previous }),
  deleteAction: (id: string) => invoke<ActionInfo[]>('delete_action', { id }),
  setActionHidden: (id: string, hidden: boolean) => invoke<ActionInfo[]>('set_action_hidden', { id, hidden }),
  actionToToml: (def: ActionDef) => invoke<string>('action_to_toml', { def }),
  actionFromToml: (text: string) => invoke<[ActionDef, string[]]>('action_from_toml', { text }),
  validateAction: (def: ActionDef) => invoke<string[]>('validate_action', { def }),
  runAction: (id: string, target: ActionTarget, inputs: Record<string, string>, runId: string) =>
    invoke<ActionRunReport>('run_action', { id, site: target.site ?? null, service: target.service ?? null, inputs, runId }),
  cancelAction: (runId: string) => invoke<null>('cancel_action', { runId }),
  runArtisan: (site: string, line: string) => invoke<ArtisanResult>('run_artisan', { site, line }),
  fixAppUrl: (site: string) => invoke<SitesState>('fix_app_url', { site }),
  addSiteProc: (site: string, label: string, command: string, withStartAll: boolean) =>
    invoke<SitesState>('add_site_proc', { site, label, command, withStartAll }),
  removeSiteProc: (site: string, id: string) => invoke<SitesState>('remove_site_proc', { site, id }),
  setSiteProcStartAll: (site: string, id: string, on: boolean) =>
    invoke<SitesState>('set_site_proc_start_all', { site, id, on }),
  setSiteProcRestartOn: (site: string, id: string, patterns: string[]) =>
    invoke<SitesState>('set_site_proc_restart_on', { site, id, patterns }),
  openTerminal: (cwd: string | null = null) => invoke<null>('open_terminal', { cwd }),
  phpIniInfo: (folder: string) => invoke<PhpIniInfo>('php_ini_info', { folder }),
  createPhpIni: (folder: string, template: string) => invoke<PhpIniInfo>('create_php_ini', { folder, template }),
  setPhpExtension: (folder: string, name: string, enabled: boolean) =>
    invoke<PhpIniInfo>('set_php_extension', { folder, name, enabled }),
  apacheIncludeStatus: () => invoke<ApacheIncludeStatus>('apache_include_status'),
  ensureApacheInclude: () => invoke<ApacheIncludeStatus>('ensure_apache_include'),
  previewNuke: () => invoke<NukePreview>('preview_nuke'),
  nuke: (cleanPath: boolean) => invoke<NukeReport>('nuke', { cleanPath }),
  readLog: (sourceId: string, offset: number | null, maxBytes: number | null) =>
    invoke<LogChunk>('read_log', { sourceId, offset, maxBytes }),
  /** `pilotlight.log`, plus `pilotlight.log.1` once the log has rotated. */
  appLogSources: () => invoke<LogSource[]>('app_log_sources'),
  listScripts: () => invoke<ScriptInfo[]>('list_scripts'),
  runScript: (name: string) => invoke<ScriptResult>('run_script', { name }),
  openPath: (target: string) => invoke<null>('open_path', { target }),
  /** Pilotlight's own GitHub pages, in the browser (fixed URLs, see `open_project_page`). */
  openProjectPage: (page: 'home' | 'releases' | 'newIssue') => invoke<null>('open_project_page', { page }),
  /** A web link from the user guide, in the browser (only the guide's sites, see `open_doc_link`). */
  openDocLink: (url: string) => invoke<null>('open_doc_link', { url }),
  /** The newer Pilotlight on GitHub, if any (see `updater.rs`). */
  checkUpdate: () => invoke<UpdateInfo | null>('check_update'),
  /** Downloads, verifies and installs `version`; on success Pilotlight closes and reopens. */
  installUpdate: (version: string) => invoke<null>('install_update', { version }),
  stopOsService: (name: string) => invoke<null>('stop_os_service', { name }),
  setupState: () => invoke<SetupState>('setup_state'),
  createRoot: (root: string) => invoke<AppConfig>('create_root', { root }),
  listAvailable: (tool: Tool, refresh = false) => invoke<AvailableVersion[]>('list_available', { tool, refresh }),
  installTool: (tool: Tool, version: string | null) => invoke<InstallReport>('install_tool', { tool, version }),
  cancelInstall: () => invoke<null>('cancel_install'),
  checkUpdates: (refresh = false) => invoke<ToolUpdate[]>('check_updates', { refresh }),
  updateTool: (tool: Tool) => invoke<InstallReport>('update_tool', { tool }),
  checkCacert: (force = false) => invoke<CacertStatus>('check_cacert', { force }),
  certificatesState: () => invoke<CertificatesState>('certificates_state'),
  addCertificateText: (pem: string) => invoke<CertAddReport>('add_certificate_text', { pem }),
  /** Opens the file picker; null when cancelled. */
  addCertificateFile: () => invoke<CertAddReport | null>('add_certificate_file'),
  removeCertificate: (file: string) => invoke<CertificatesState>('remove_certificate', { file }),
  addSiteCaToBundle: () => invoke<CertificatesState>('add_site_ca_to_bundle'),
  pickZip: (title: string) => invoke<string | null>('pick_zip', { title }),
  installFromZip: (tool: Tool, path: string) => invoke<InstallReport>('install_from_zip', { tool, path }),
  /** Moves an unused version folder to the Recycle Bin; refused while it is in use, running, pinned or in a profile. */
  deleteToolVersion: (tool: Tool, folder: string) => invoke<SetupState>('delete_tool_version', { tool, folder }),
  addToolToPath: (tool: Tool) => invoke<SetupState>('add_tool_to_path', { tool }),
  setNodeVersion: (folder: string) => invoke<NodeVersionReport>('set_node_version', { folder }),
  listSchedules: () => invoke<SchedulesState>('list_schedules'),
  previewScheduleWhen: (when: ScheduleWhen) => invoke<WhenPreview>('preview_schedule_when', { when }),
  saveSchedule: (def: ScheduleDef) => invoke<SchedulesState>('save_schedule', { def }),
  deleteSchedule: (id: string) => invoke<SchedulesState>('delete_schedule', { id }),
  setSchedulePaused: (id: string, paused: boolean) => invoke<SchedulesState>('set_schedule_paused', { id, paused }),
  runScheduleNow: (id: string) => invoke<SchedulesState>('run_schedule_now', { id }),
  cancelScheduleRun: (id: string) => invoke<boolean>('cancel_schedule_run', { id }),
  scheduleHistory: (id: string) => invoke<RunRecord[]>('schedule_history', { id }),
  schedulePresets: (site: string) => invoke<SchedulePreset[]>('schedule_presets', { site }),
  importCronical: (lines: number[]) => invoke<SchedulesState>('import_cronical', { lines }),
  stopCronical: () => invoke<SchedulesState>('stop_cronical'),
};

export const on = {
  updateProgress: (cb: (p: UpdateProgress) => void): Promise<UnlistenFn> =>
    listen<UpdateProgress>('update://progress', (e) => cb(e.payload)),
  monitorTick: (cb: (p: MonitorTick) => void): Promise<UnlistenFn> =>
    listen<MonitorTick>('monitor://tick', (e) => cb(e.payload)),
  servicesChanged: (cb: (p: ServiceStatus[]) => void): Promise<UnlistenFn> =>
    listen<ServiceStatus[]>('services://changed', (e) => cb(e.payload)),
  servicesCrashed: (cb: (p: CrashNotice[]) => void): Promise<UnlistenFn> =>
    listen<CrashNotice[]>('services://crashed', (e) => cb(e.payload)),
  phpProgress: (cb: (p: PhpProgress) => void): Promise<UnlistenFn> =>
    listen<PhpProgress>('php://progress', (e) => cb(e.payload)),
  actionProgress: (cb: (p: ActionProgress) => void): Promise<UnlistenFn> =>
    listen<ActionProgress>('actions://progress', (e) => cb(e.payload)),
  newSiteProgress: (cb: (p: NewSiteProgress) => void): Promise<UnlistenFn> =>
    listen<NewSiteProgress>('sites://new-site', (e) => cb(e.payload)),
  cacertUpdated: (cb: (p: CacertStatus) => void): Promise<UnlistenFn> =>
    listen<CacertStatus>('setup://cacert', (e) => cb(e.payload)),
  installProgress: (cb: (p: InstallProgress) => void): Promise<UnlistenFn> =>
    listen<InstallProgress>('install://progress', (e) => cb(e.payload)),
  schedulesChanged: (cb: () => void): Promise<UnlistenFn> => listen('schedules://changed', () => cb()),
  scheduleAlert: (cb: (p: ScheduleAlert) => void): Promise<UnlistenFn> =>
    listen<ScheduleAlert>('schedules://alert', (e) => cb(e.payload)),
  phpDone: (cb: (p: PhpDone) => void): Promise<UnlistenFn> => listen<PhpDone>('php://done', (e) => cb(e.payload)),
  profileSwitched: (cb: (p: ProfileDone) => void): Promise<UnlistenFn> =>
    listen<ProfileDone>('profiles://switched', (e) => cb(e.payload)),
};
