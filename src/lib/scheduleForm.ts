import type { ScheduleWhen } from './types';

/** How the editor shows a `when`: the friendly forms all map to `every` or a cron expression. */
export type WhenMode = 'every' | 'daily' | 'weekly' | 'cron';
export type EveryUnit = 'seconds' | 'minutes' | 'hours';
export interface WhenForm {
  mode: WhenMode;
  n: number;
  unit: EveryUnit;
  /** HH:MM */
  time: string;
  /** 0 = Sunday. */
  days: number[];
  expr: string;
}

export const UNIT_SECONDS: Record<EveryUnit, number> = { seconds: 1, minutes: 60, hours: 3600 };
export const DAY_NAMES = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];

const pad = (n: number) => String(n).padStart(2, '0');

/** Reads a `when` into the form, picking the friendliest mode that says the same thing. */
export function toForm(when: ScheduleWhen): WhenForm {
  const base: WhenForm = { mode: 'cron', n: 1, unit: 'minutes', time: '03:00', days: [1], expr: '' };
  if (when.kind === 'every') {
    const s = when.seconds;
    const unit: EveryUnit = s % 3600 === 0 ? 'hours' : s % 60 === 0 ? 'minutes' : 'seconds';
    return { ...base, mode: 'every', unit, n: s / UNIT_SECONDS[unit] };
  }
  const expr = when.expr.trim();
  const daily = /^(\d{1,2}) (\d{1,2}) \* \* \*$/.exec(expr);
  if (daily) {
    const [, mi = '', h = ''] = daily;
    if (+mi < 60 && +h < 24) return { ...base, mode: 'daily', time: `${pad(+h)}:${pad(+mi)}`, expr };
  }
  const weekly = /^(\d{1,2}) (\d{1,2}) \* \* ([0-6](?:,[0-6])*)$/.exec(expr);
  if (weekly) {
    const [, mi = '', h = '', list = ''] = weekly;
    if (+mi < 60 && +h < 24) {
      const days = [...new Set(list.split(',').map(Number))].sort();
      return { ...base, mode: 'weekly', time: `${pad(+h)}:${pad(+mi)}`, days, expr };
    }
  }
  return { ...base, mode: 'cron', expr };
}

/** The `when` a form means (null while it is incomplete). */
export function fromForm(f: WhenForm): ScheduleWhen | null {
  const [h, m] = f.time.split(':').map(Number);
  const timeOk = Number.isInteger(h) && Number.isInteger(m);
  switch (f.mode) {
    case 'every':
      return Number.isInteger(f.n) && f.n > 0 ? { kind: 'every', seconds: f.n * UNIT_SECONDS[f.unit] } : null;
    case 'daily':
      return timeOk ? { kind: 'cron', expr: `${m} ${h} * * *` } : null;
    case 'weekly':
      return timeOk && f.days.length ? { kind: 'cron', expr: `${m} ${h} * * ${[...f.days].sort().join(',')}` } : null;
    case 'cron':
      return f.expr.trim() ? { kind: 'cron', expr: f.expr.trim() } : null;
  }
}

/** "14:05" today, "Tue 03:00" this week, else "18 Nov 03:00". */
export function formatWhen(ms: number, now = Date.now(), seconds = false): string {
  const d = new Date(ms);
  const time = `${pad(d.getHours())}:${pad(d.getMinutes())}${seconds || d.getSeconds() ? `:${pad(d.getSeconds())}` : ''}`;
  const today = new Date(now);
  if (d.toDateString() === today.toDateString()) return time;
  if (Math.abs(ms - now) < 6 * 86_400_000) return `${DAY_NAMES[d.getDay()]} ${time}`;
  return `${d.getDate()} ${d.toLocaleString('en', { month: 'short' })} ${time}`;
}

/** "3 min ago", "in 20 s". */
export function relative(ms: number, now = Date.now()): string {
  const diff = Math.round((ms - now) / 1000);
  const a = Math.abs(diff);
  const v = a < 60 ? `${a} s` : a < 3600 ? `${Math.round(a / 60)} min` : a < 86_400 ? `${Math.round(a / 3600)} h` : `${Math.round(a / 86_400)} d`;
  return diff >= 0 ? `in ${v}` : `${v} ago`;
}

export function duration(ms: number): string {
  if (ms < 1000) return `${ms} ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)} s`;
  return `${Math.floor(ms / 60_000)} min ${Math.round((ms % 60_000) / 1000)} s`;
}

export function secondsText(s: number): string {
  if (s % 3600 === 0) return `${s / 3600} h`;
  if (s % 60 === 0) return `${s / 60} min`;
  return `${s} s`;
}
