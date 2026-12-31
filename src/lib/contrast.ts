/**
 * WCAG contrast for theme colours. Settings uses it to warn about a theme whose text is hard to
 * read; contrast.test.ts holds every built-in theme to the same rule.
 *
 * Where each kind of text sits in the app:
 * - neutral text (fg, muted, faint) is read on every surface, including card-hi, the hover and
 *   selected tint, so it must pass on all four;
 * - status text (accent, ok, danger, info) appears on the page and on cards, not on the sidebar
 *   or the hover tint, so it is checked there only.
 */

/** Smallest ratio for body-size text (WCAG AA). */
export const MIN_TEXT_RATIO = 4.5;

const NEUTRAL_SURFACES = ['surface', 'sidebar', 'card', 'card-hi'] as const;
const STATUS_SURFACES = ['surface', 'card'] as const;

/** Text role -> the surface roles it must read on. */
export const TEXT_ON: Record<string, readonly string[]> = {
  fg: NEUTRAL_SURFACES,
  muted: NEUTRAL_SURFACES,
  faint: NEUTRAL_SURFACES,
  accent: STATUS_SURFACES,
  ok: STATUS_SURFACES,
  danger: STATUS_SURFACES,
  info: STATUS_SURFACES,
};

function channel(v: number): number {
  const c = v / 255;
  return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

/** Relative luminance of `#rrggbb` (0 = black, 1 = white). NaN for anything else. */
export function luminance(hex: string): number {
  const m = /^#([0-9a-f]{6})$/i.exec(hex);
  if (!m) return NaN;
  const n = parseInt(m[1] ?? '', 16);
  return 0.2126 * channel((n >> 16) & 255) + 0.7152 * channel((n >> 8) & 255) + 0.0722 * channel(n & 255);
}

/** Contrast ratio between two `#rrggbb` colours, from 1 to 21. NaN if either is malformed. */
export function contrastRatio(a: string, b: string): number {
  const la = luminance(a);
  const lb = luminance(b);
  if (Number.isNaN(la) || Number.isNaN(lb)) return NaN;
  const [hi, lo] = la > lb ? [la, lb] : [lb, la];
  return (hi + 0.05) / (lo + 0.05);
}

export interface ContrastIssue {
  text: string;
  on: string;
  ratio: number;
}

/**
 * Each text role that falls below MIN_TEXT_RATIO, with the surface it is worst on. Roles missing
 * from `colors` are skipped (the backend fills them in).
 */
export function contrastIssues(colors: Record<string, string | undefined>): ContrastIssue[] {
  const issues: ContrastIssue[] = [];
  for (const [text, surfaces] of Object.entries(TEXT_ON)) {
    const fg = colors[text];
    if (!fg) continue;
    let worst: ContrastIssue | null = null;
    for (const on of surfaces) {
      const bg = colors[on];
      if (!bg) continue;
      const ratio = contrastRatio(fg, bg);
      if (Number.isNaN(ratio)) continue;
      if (!worst || ratio < worst.ratio) worst = { text, on, ratio };
    }
    if (worst && worst.ratio < MIN_TEXT_RATIO) issues.push(worst);
  }
  return issues;
}
