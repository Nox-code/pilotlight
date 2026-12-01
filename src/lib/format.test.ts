import { describe, expect, it } from 'vitest';
import { bytes, pct, relTime, uptime } from './format';

describe('bytes', () => {
  it('picks the unit and rounds to one decimal under 100', () => {
    expect(bytes(0)).toBe('0 B');
    expect(bytes(1023)).toBe('1023 B');
    expect(bytes(1024)).toBe('1.0 KB');
    expect(bytes(1536)).toBe('1.5 KB');
    expect(bytes(150 * 1024 * 1024)).toBe('150 MB');
    expect(bytes(2 * 1024 ** 5)).toBe('2048 TB');
  });

  it('shows a dash for nonsense', () => {
    expect(bytes(-1)).toBe('-');
    expect(bytes(Number.NaN)).toBe('-');
    expect(bytes(Number.POSITIVE_INFINITY)).toBe('-');
  });
});

describe('pct', () => {
  it('keeps a decimal under 10 only', () => {
    expect(pct(3.14159)).toBe('3.1%');
    expect(pct(42.6)).toBe('43%');
    expect(pct(Number.NaN)).toBe('-');
  });
});

describe('uptime', () => {
  it('shows the two largest units', () => {
    expect(uptime(5.9)).toBe('5s');
    expect(uptime(125)).toBe('2m 5s');
    expect(uptime(3 * 3600 + 7 * 60)).toBe('3h 7m');
    expect(uptime(2 * 86400 + 5 * 3600 + 59)).toBe('2d 5h');
  });

  it('shows a dash when unknown', () => {
    expect(uptime(null)).toBe('-');
    expect(uptime(-1)).toBe('-');
  });
});

describe('relTime', () => {
  const now = 1_800_000_000_000;

  it('counts back from now', () => {
    expect(relTime(now - 2_000, now)).toBe('just now');
    expect(relTime(now - 30_000, now)).toBe('30s ago');
    expect(relTime(now - 5 * 60_000, now)).toBe('5 min ago');
    expect(relTime(now - 3 * 3_600_000, now)).toBe('3 h ago');
    expect(relTime(now - 2 * 86_400_000, now)).toBe('2 d ago');
  });

  it('treats the future as now and null as unknown', () => {
    expect(relTime(now + 60_000, now)).toBe('just now');
    expect(relTime(null, now)).toBe('-');
  });
});
