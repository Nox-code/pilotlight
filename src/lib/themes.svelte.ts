/**
 * Themes are JSON files read by the backend (built-ins from src-tauri/defaults/themes, the
 * user's own from {PILOTLIGHT_HOME}\themes). Applying one sets the `--color-<role>` variables on
 * <html>; the same style string on any element previews a theme there (Settings' cards).
 */
import { api } from './api';
import type { ThemeInfo, ThemesState } from './types';

/** Every colour role: the CSS variables are `--color-<role>`. */
export const ROLES = [
  'surface',
  'sidebar',
  'card',
  'card-hi',
  'line',
  'fg',
  'muted',
  'faint',
  'accent',
  'accent-dim',
  'warn',
  'warn-dim',
  'ok',
  'ok-dim',
  'danger',
  'danger-dim',
  'info',
  'focus',
  'overlay',
] as const;

type Look = Pick<ThemeInfo, 'id' | 'light' | 'colors'>;

/** Inline style that gives an element (and everything in it) the theme's colours. */
export function themeStyle(t: Pick<ThemeInfo, 'light' | 'colors'>): string {
  return [`color-scheme:${t.light ? 'light' : 'dark'}`, ...ROLES.filter((r) => t.colors[r]).map((r) => `--color-${r}:${t.colors[r]}`)].join(';');
}

const KEY = 'pilotlight-theme-look';

/** Paints the whole window in `t` and caches it, so the next launch paints it before the backend answers. */
export function applyTheme(t: Look | null | undefined): void {
  if (!t) return;
  const html = document.documentElement;
  // through the CSSOM: the CSP refuses style attributes set with setAttribute
  html.style.cssText = `${themeStyle(t)};background:${t.colors.surface}`;
  html.dataset.theme = t.id;
  try {
    localStorage.setItem(KEY, JSON.stringify({ id: t.id, light: t.light, colors: t.colors }));
  } catch {
    /* storage unavailable: pilotlight.json still has the choice */
  }
}

/** The look cached by the last run (the default stylesheet colours when there is none). */
export function applyCached(): void {
  try {
    const raw = localStorage.getItem(KEY);
    if (raw) applyTheme(JSON.parse(raw) as Look);
  } catch {
    /* a bad cache: the backend's answer repaints shortly */
  }
}

class ThemesStore {
  state = $state<ThemesState | null>(null);

  async refresh(): Promise<ThemesState> {
    this.state = await api.listThemes();
    return this.state;
  }

  /** Theme `id`, else the default (the first). */
  find(id: string | null | undefined): ThemeInfo | null {
    const all = this.state?.themes ?? [];
    return all.find((t) => t.id === id) ?? all.find((t) => t.id === 'soot') ?? all[0] ?? null;
  }

  /** Reads the themes and paints theme `id` (after a file changed, too). */
  async apply(id: string | null | undefined): Promise<void> {
    await this.refresh();
    applyTheme(this.find(id));
  }
}

export const themes = new ThemesStore();
