/**
 * Themes Kiln ships. Each id has a `[data-theme]` block in src/app.css (the default one lives
 * in `@theme`) and an entry in `THEMES` in src-tauri/src/config.rs (title bar + background).
 */
export const themes = [
  { id: 'soot', label: 'Soot and glaze', description: 'Warm soot-black, amber heat, celadon glaze' },
  { id: 'porcelain', label: 'Porcelain', description: 'Light: unglazed bisque with iron-oxide accents' },
  { id: 'raku', label: 'Raku', description: 'Smoky charcoal, copper and turquoise crackle' },
  { id: 'cobalt-night', label: 'Cobalt night', description: 'Deep ink blue with cobalt and mint' },
  { id: 'blue-and-white', label: 'Blue and white', description: 'Light: cobalt on white porcelain' },
  { id: 'contrast', label: 'High contrast', description: 'Black and white with yellow, for maximum legibility' },
] as const;

export type ThemeId = (typeof themes)[number]['id'];

const KEY = 'kiln-theme';

function known(id: string | null | undefined): ThemeId {
  return themes.find((t) => t.id === id)?.id ?? themes[0].id;
}

/** Sets `data-theme` on <html> and caches it so the next launch paints the right theme first. */
export function applyTheme(id: string | null | undefined): ThemeId {
  const theme = known(id);
  const html = document.documentElement;
  html.dataset.theme = theme;
  html.removeAttribute('style'); // index.html's pre-paint dark background
  try {
    localStorage.setItem(KEY, theme);
  } catch {
    /* storage unavailable: kiln.json still has it */
  }
  return theme;
}

/** The theme cached by the last run (kiln.json is the source of truth once loaded). */
export function cachedTheme(): string | null {
  try {
    return localStorage.getItem(KEY);
  } catch {
    return null;
  }
}
