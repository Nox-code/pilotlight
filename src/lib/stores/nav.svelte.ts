export type View = 'dashboard' | 'monitor' | 'logs' | 'php' | 'settings';

class NavStore {
  view = $state<View>('dashboard');
  paletteOpen = $state(false);
  nukeOpen = $state(false);
  nukeRunning = $state(false);
  /** Service whose logs the Logs view should open on next mount; consumed by the view. */
  logService = $state<string | null>(null);

  go(view: View): void {
    this.view = view;
  }
  showLogs(service: string): void {
    this.logService = service;
    this.view = 'logs';
  }
  togglePalette(): void {
    this.paletteOpen = !this.paletteOpen;
  }
}

export const nav = new NavStore();
