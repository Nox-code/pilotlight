/**
 * Control density: "compact" tightens buttons, selects and list rows (the tokens in app.css).
 * It is kept per PC in this window's storage, like the cached theme, so the first paint matches.
 */
export type Density = 'comfortable' | 'compact';

const KEY = 'pilotlight-density';

export function readDensity(): Density {
  try {
    return localStorage.getItem(KEY) === 'compact' ? 'compact' : 'comfortable';
  } catch {
    return 'comfortable';
  }
}

export function applyDensity(d: Density): void {
  document.documentElement.dataset.density = d;
  try {
    localStorage.setItem(KEY, d);
  } catch {
    /* storage unavailable: the choice lasts until the window reloads */
  }
}
