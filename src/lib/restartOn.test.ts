import { describe, expect, it } from 'vitest';
import { formatRestartOn, parseRestartOn } from './restartOn';

describe('restart-on patterns', () => {
  it('splits what a user types, ignoring blanks', () => {
    expect(parseRestartOn(' .env, app/**/*.php ,, config/** ')).toEqual(['.env', 'app/**/*.php', 'config/**']);
    expect(parseRestartOn('   ')).toEqual([]);
    expect(parseRestartOn('')).toEqual([]);
  });

  it('formats them back for the field', () => {
    expect(formatRestartOn(['.env', 'app/**/*.php'])).toBe('.env, app/**/*.php');
    expect(formatRestartOn(parseRestartOn(formatRestartOn(['a', 'b/c'])))).toBe('a, b/c');
  });
});
