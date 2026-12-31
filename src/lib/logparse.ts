/**
 * Splits log lines into entries with a severity, so the viewer can colour, filter and fold them.
 * Understands Laravel (`[date] env.LEVEL: message` followed by a multi-line stack trace), Apache
 * (`[date] [module:level] ...`), Nginx (`date [level] pid#tid: ...`), MySQL and MariaDB
 * (`date 0 [Level] ...`), PostgreSQL (`date time zone [pid] LEVEL:  message`), Redis
 * (`pid:M 20 Nov 2026 17:59:36.007 * message`), PHP error logs (`PHP Fatal error: ...`) and
 * Pilotlight's own log (`date time LEVEL message`). Anything else is one plain entry per line.
 */

export type Level = 'error' | 'warning' | 'info' | 'debug';

export interface LogEntry {
  /** Index of the entry's first line in the input (stable key while lines only get appended). */
  start: number;
  level: Level | null;
  head: string;
  /** Continuation lines (stack traces, context JSON). */
  body: string[];
  /** Laravel entries swallow every following line until the next header. */
  laravel: boolean;
}

const LARAVEL = /^\[\d{4}-\d{2}-\d{2}[ T][^\]]*\] [\w-]+\.(EMERGENCY|ALERT|CRITICAL|ERROR|WARNING|NOTICE|INFO|DEBUG):/;
const APACHE = /^\[[^\]]+\] \[(?:[\w-]+:)?(emerg|alert|crit|error|warn|notice|info|debug|trace\d)\]/;
const NGINX = /^\d{4}\/\d{2}\/\d{2} \d{2}:\d{2}:\d{2} \[(emerg|alert|crit|error|warn|notice|info|debug)\] /;
/** MySQL writes `2026-11-30T10:00:00.123456Z`, MariaDB `2026-11-30 10:00:00` with the hour padded by a space. */
const MYSQL = /^\d{4}-\d{2}-\d{2}(?:T| {1,2})[\d:.]+Z? \d+ \[(ERROR|Warning|System|Note)\]/;
/** PostgreSQL's default `log_line_prefix` is `%m [%p] `: `2026-11-20 17:59:36.007 GMT [6740] LOG:  ...`. */
const POSTGRES = /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}(?:\.\d+)? \S+ \[\d+\] (PANIC|FATAL|ERROR|WARNING|NOTICE|LOG|INFO|TIP|DEBUG\d):/;
/** The lines that explain the entry above them (`DETAIL:`, `HINT:`, `STATEMENT:`...), same prefix. */
const POSTGRES_CONT = /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}(?:\.\d+)? \S+ \[\d+\] (STATEMENT|DETAIL|HINT|CONTEXT|QUERY|LOCATION):/;
/** Redis: `pid:role DD Mon YYYY HH:MM:SS.mmm marker`, marker `.` debug, `-` verbose, `*` notice, `#` warning. */
const REDIS = /^\d+:[XCSM] \d{1,2} [A-Z][a-z]{2} \d{4} \d{2}:\d{2}:\d{2}\.\d{3} ([.\-*#]) /;
const PHP = /^(?:\[[^\]]+\] )?PHP (Fatal error|Parse error|Warning|Notice|Deprecated|Stack trace)/;
/** Pilotlight's own `pilotlight.log`: `2026-12-01 14:03:22 WARN  message` (continuations are indented). */
const PILOTLIGHT = /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2} (ERROR|WARN|INFO|DEBUG|TRACE) /;

function laravelLevel(l: string): Level {
  if (l === 'WARNING') return 'warning';
  if (l === 'NOTICE' || l === 'INFO') return 'info';
  if (l === 'DEBUG') return 'debug';
  return 'error';
}

/** Apache and Nginx use the same level names. */
function serverLevel(l: string): Level {
  if (l === 'warn') return 'warning';
  if (l === 'notice' || l === 'info') return 'info';
  if (l === 'debug' || l.startsWith('trace')) return 'debug';
  return 'error';
}

/** `{ level, laravel }` when `line` starts an entry of a known format, else null. */
export function classify(line: string): { level: Level | null; laravel: boolean } | null {
  let m = LARAVEL.exec(line);
  if (m) return { level: laravelLevel(m[1]!), laravel: true };
  m = APACHE.exec(line) ?? NGINX.exec(line);
  if (m) return { level: serverLevel(m[1]!), laravel: false };
  m = MYSQL.exec(line);
  if (m) return { level: m[1] === 'ERROR' ? 'error' : m[1] === 'Warning' ? 'warning' : 'info', laravel: false };
  m = POSTGRES.exec(line);
  if (m) {
    const k = m[1]!;
    const level: Level = k === 'PANIC' || k === 'FATAL' || k === 'ERROR' ? 'error'
      : k === 'WARNING' ? 'warning'
      : k.startsWith('DEBUG') ? 'debug'
      : 'info';
    return { level, laravel: false };
  }
  if (POSTGRES_CONT.test(line)) return null; // belongs to the entry above it
  m = REDIS.exec(line);
  if (m) {
    const marker = m[1]!;
    return { level: marker === '#' ? 'warning' : marker === '.' ? 'debug' : 'info', laravel: false };
  }
  m = PHP.exec(line);
  if (m) {
    const k = m[1]!;
    if (k === 'Stack trace') return null; // belongs to the error above it
    return { level: k.endsWith('error') ? 'error' : k === 'Warning' ? 'warning' : 'info', laravel: false };
  }
  m = PILOTLIGHT.exec(line);
  if (m) {
    const k = m[1]!;
    return { level: k === 'ERROR' ? 'error' : k === 'WARN' ? 'warning' : k === 'INFO' ? 'info' : 'debug', laravel: false };
  }
  return null;
}

/** Groups `lines` into entries. */
export function parseEntries(lines: readonly string[]): LogEntry[] {
  const out: LogEntry[] = [];
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]!;
    const c = classify(line);
    const prev = out[out.length - 1];
    if (c) {
      out.push({ start: i, level: c.level, head: line, body: [], laravel: c.laravel });
    } else if (prev && (prev.laravel || POSTGRES_CONT.test(line) || /^\s|^#\d|^(PHP )?Stack trace|^PHP\s+\d+\./.test(line))) {
      prev.body.push(line);
    } else {
      out.push({ start: i, level: null, head: line, body: [], laravel: false });
    }
  }
  return out;
}

const RANK: Record<Level, number> = { error: 3, warning: 2, info: 1, debug: 0 };

export type LevelFilter = 'all' | 'warning' | 'error';

/** Entries at or above `min` that contain `query` (case-insensitive) in any line. */
export function filterEntries(entries: readonly LogEntry[], min: LevelFilter, query: string): LogEntry[] {
  const q = query.trim().toLowerCase();
  const floor = min === 'all' ? -1 : RANK[min];
  return entries.filter((e) => {
    if (floor >= 0 && (e.level === null || RANK[e.level] < floor)) return false;
    if (!q) return true;
    return e.head.toLowerCase().includes(q) || e.body.some((b) => b.toLowerCase().includes(q));
  });
}

/** Counts per level, for the filter labels. */
export function countLevels(entries: readonly LogEntry[]): Record<Level, number> {
  const c: Record<Level, number> = { error: 0, warning: 0, info: 0, debug: 0 };
  for (const e of entries) if (e.level) c[e.level]++;
  return c;
}
