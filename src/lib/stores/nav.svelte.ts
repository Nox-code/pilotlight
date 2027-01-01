export const VIEWS = ['setup', 'dashboard', 'sites', 'databases', 'mail', 'actions', 'schedules', 'monitor', 'logs', 'doctor', 'php', 'config', 'history', 'certificates', 'settings', 'help'] as const;
export type View = (typeof VIEWS)[number];

class NavStore {
  view = $state<View>('dashboard');
  paletteOpen = $state(false);
  nukeOpen = $state(false);
  nukeRunning = $state(false);
  /** Log group the Logs view should open next (a service name or `site:<name>`); consumed by the view. */
  logService = $state<string | null>(null);
  /** A specific source within that group (else its first). */
  logSourceId = $state<string | null>(null);
  /** Path of the file the History page should open next; consumed by the view. */
  historyFile = $state<string | null>(null);
  /** Guide the Help page shows, and the section to scroll to. */
  helpPage = $state('README');
  helpAnchor = $state<string | null>(null);
  /** Something a page should do once it opens (`new-site` on Sites); consumed by that page. */
  intent = $state<string | null>(null);

  go(view: View): void {
    this.view = view;
  }
  showLogs(service: string, sourceId: string | null = null): void {
    this.logService = service;
    this.logSourceId = sourceId;
    this.view = 'logs';
  }
  showHistory(path: string): void {
    this.historyFile = path;
    this.view = 'history';
  }
  openHelp(slug: string, anchor: string | null = null): void {
    this.helpPage = slug;
    this.helpAnchor = anchor;
    this.view = 'help';
  }
  togglePalette(): void {
    this.paletteOpen = !this.paletteOpen;
  }
}

export const nav = new NavStore();
