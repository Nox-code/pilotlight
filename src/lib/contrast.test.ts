import { describe, expect, it } from 'vitest';
import { contrastIssues, contrastRatio, MIN_TEXT_RATIO } from './contrast';

// every built-in theme file, read as JSON by Vite (no Node types needed)
const BUILTIN = import.meta.glob<{ name: string; colors: Record<string, string> }>('../../src-tauri/defaults/themes/*.json', {
  eager: true,
  import: 'default',
});

describe('contrastRatio', () => {
  it('is 21 for black on white and 1 for a colour on itself', () => {
    expect(contrastRatio('#000000', '#ffffff')).toBeCloseTo(21, 5);
    expect(contrastRatio('#336699', '#336699')).toBeCloseTo(1, 5);
  });
  it('is symmetric, and NaN for a malformed colour', () => {
    expect(contrastRatio('#ece5dc', '#131110')).toBeCloseTo(contrastRatio('#131110', '#ece5dc'), 10);
    expect(Number.isNaN(contrastRatio('amber', '#000000'))).toBe(true);
  });
});

describe('contrastIssues', () => {
  it('flags faint text that is too faint on the card', () => {
    const issues = contrastIssues({ surface: '#131110', card: '#221e1b', fg: '#ece5dc', faint: '#7d736a' });
    const faint = issues.find((i) => i.text === 'faint');
    expect(faint?.ratio).toBeLessThan(MIN_TEXT_RATIO);
  });
  it('passes a well-contrasted theme and skips missing roles', () => {
    expect(contrastIssues({ surface: '#000000', card: '#111111', fg: '#ffffff' })).toEqual([]);
  });
  it('does not hold status text to the hover tint, where it never sits', () => {
    const colors = { surface: '#000000', sidebar: '#111111', card: '#000000', 'card-hi': '#333333', accent: '#777777' };
    expect(contrastIssues(colors)).toEqual([]);
  });
});

describe('built-in themes', () => {
  const names = Object.keys(BUILTIN);
  it('found the built-in theme files', () => {
    expect(names.length).toBeGreaterThanOrEqual(13);
  });
  for (const file of names) {
    it(`${file.split('/').pop()} reads at 4.5:1 where its text sits`, () => {
      const theme = BUILTIN[file]!;
      expect(contrastIssues(theme.colors)).toEqual([]);
    });
  }
});
