import { describe, expect, it } from 'vitest';
import type { ScheduleWhen } from './types';
import { duration, formatWhen, fromForm, relative, secondsText, toForm, type WhenForm } from './scheduleForm';

describe('toForm', () => {
  it('reads every-N into the largest whole unit', () => {
    expect(toForm({ kind: 'every', seconds: 7200 })).toMatchObject({ mode: 'every', n: 2, unit: 'hours' });
    expect(toForm({ kind: 'every', seconds: 300 })).toMatchObject({ mode: 'every', n: 5, unit: 'minutes' });
    expect(toForm({ kind: 'every', seconds: 45 })).toMatchObject({ mode: 'every', n: 45, unit: 'seconds' });
  });

  it('reads a daily cron as a time', () => {
    expect(toForm({ kind: 'cron', expr: '5 3 * * *' })).toMatchObject({ mode: 'daily', time: '03:05' });
  });

  it('reads a weekly cron as a time and sorted, unique days', () => {
    expect(toForm({ kind: 'cron', expr: ' 30 22 * * 5,1,1 ' })).toMatchObject({ mode: 'weekly', time: '22:30', days: [1, 5] });
  });

  it('keeps anything else as a cron expression', () => {
    expect(toForm({ kind: 'cron', expr: '*/5 * * * *' })).toMatchObject({ mode: 'cron', expr: '*/5 * * * *' });
    expect(toForm({ kind: 'cron', expr: '70 3 * * *' })).toMatchObject({ mode: 'cron' });
    expect(toForm({ kind: 'cron', expr: '0 25 * * 1' })).toMatchObject({ mode: 'cron' });
  });
});

describe('fromForm', () => {
  const base: WhenForm = { mode: 'cron', n: 1, unit: 'minutes', time: '03:00', days: [1], expr: '' };

  it('writes each mode back', () => {
    expect(fromForm({ ...base, mode: 'every', n: 3, unit: 'hours' })).toEqual({ kind: 'every', seconds: 10800 });
    expect(fromForm({ ...base, mode: 'daily', time: '04:07' })).toEqual({ kind: 'cron', expr: '7 4 * * *' });
    expect(fromForm({ ...base, mode: 'weekly', time: '22:30', days: [5, 1] })).toEqual({ kind: 'cron', expr: '30 22 * * 1,5' });
    expect(fromForm({ ...base, mode: 'cron', expr: ' 0 * * * * ' })).toEqual({ kind: 'cron', expr: '0 * * * *' });
  });

  it('is null while the form is incomplete', () => {
    expect(fromForm({ ...base, mode: 'every', n: 0 })).toBeNull();
    expect(fromForm({ ...base, mode: 'every', n: 1.5 })).toBeNull();
    expect(fromForm({ ...base, mode: 'daily', time: '' })).toBeNull();
    expect(fromForm({ ...base, mode: 'weekly', days: [] })).toBeNull();
    expect(fromForm({ ...base, mode: 'cron', expr: '   ' })).toBeNull();
  });

  it('round-trips through toForm', () => {
    const whens: ScheduleWhen[] = [
      { kind: 'every', seconds: 900 },
      { kind: 'cron', expr: '15 2 * * *' },
      { kind: 'cron', expr: '0 9 * * 1,3,5' },
      { kind: 'cron', expr: '*/10 8-18 * * 1-5' },
    ];
    for (const when of whens) expect(fromForm(toForm(when))).toEqual(when);
  });
});

describe('formatWhen', () => {
  // Wednesday 18 Nov 2026, noon, in the machine's own time zone (formatWhen shows local time)
  const now = new Date(2026, 10, 18, 12, 0, 0).getTime();

  it('shows only the time today, with seconds when there are any or when asked', () => {
    expect(formatWhen(new Date(2026, 10, 18, 14, 5).getTime(), now)).toBe('14:05');
    expect(formatWhen(new Date(2026, 10, 18, 14, 5, 9).getTime(), now)).toBe('14:05:09');
    expect(formatWhen(new Date(2026, 10, 18, 14, 5).getTime(), now, true)).toBe('14:05:00');
  });

  it('shows the weekday within six days and the date beyond', () => {
    expect(formatWhen(new Date(2026, 10, 20, 3, 0).getTime(), now)).toBe('Fri 03:00');
    expect(formatWhen(new Date(2026, 10, 30, 3, 0).getTime(), now)).toBe('30 Nov 03:00');
  });
});

describe('relative, duration and secondsText', () => {
  it('says how far away a time is', () => {
    const now = 1_800_000_000_000;
    expect(relative(now + 20_000, now)).toBe('in 20 s');
    expect(relative(now - 3 * 60_000, now)).toBe('3 min ago');
    expect(relative(now + 5 * 3_600_000, now)).toBe('in 5 h');
    expect(relative(now - 2 * 86_400_000, now)).toBe('2 d ago');
  });

  it('formats run durations', () => {
    expect(duration(850)).toBe('850 ms');
    expect(duration(12_345)).toBe('12.3 s');
    expect(duration(185_000)).toBe('3 min 5 s');
  });

  it('formats an interval in its largest whole unit', () => {
    expect(secondsText(7200)).toBe('2 h');
    expect(secondsText(120)).toBe('2 min');
    expect(secondsText(90)).toBe('90 s');
  });
});
