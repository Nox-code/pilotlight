export type View = 'setup' | 'dashboard' | 'sites' | 'databases' | 'mail' | 'actions' | 'schedules' | 'monitor' | 'logs' | 'php' | 'config' | 'settings';

class NavStore {
  view = $state<View>('dashboard');
  paletteOpen = $state(false);
  nukeOpen = $state(false);
  nukeRunning = $state(false);
  /** Log group the Logs view should open next (a service name or `site:<name>`); consumed by the view. */
  logService = $state<string | null>(null);
  /** A specific source within that group (else its first). */
  logSourceId = $state<string | null>(null);

  go(view: View): void {
    this.view = view;
  }
  showLogs(service: string, sourceId: string | null = null): void {
    this.logService = service;
    this.logSourceId = sourceId;
    this.view = 'logs';
  }
  togglePalette(): void {
    this.paletteOpen = !this.paletteOpen;
  }
}

export const nav = new NavStore();
