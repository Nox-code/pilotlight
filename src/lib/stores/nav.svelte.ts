export type View = 'dashboard' | 'monitor' | 'logs' | 'php' | 'settings';

class NavStore {
  view = $state<View>('dashboard');
  paletteOpen = $state(false);
  nukeOpen = $state(false);
  nukeRunning = $state(false);

  go(view: View): void {
    this.view = view;
  }
  togglePalette(): void {
    this.paletteOpen = !this.paletteOpen;
  }
}

export const nav = new NavStore();
