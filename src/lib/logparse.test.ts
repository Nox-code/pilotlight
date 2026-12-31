import { describe, expect, it } from 'vitest';
import { classify, countLevels, filterEntries, parseEntries } from './logparse';

describe('classify', () => {
  it('recognises Laravel entries and their levels', () => {
    expect(classify('[2026-11-30 10:00:00] local.ERROR: boom')).toEqual({ level: 'error', laravel: true });
    expect(classify('[2026-11-30T10:00:00.000000+00:00] production.WARNING: slow')).toEqual({ level: 'warning', laravel: true });
    expect(classify('[2026-11-30 10:00:00] local.NOTICE: hi')).toEqual({ level: 'info', laravel: true });
    expect(classify('[2026-11-30 10:00:00] local.DEBUG: q')).toEqual({ level: 'debug', laravel: true });
    expect(classify('[2026-11-30 10:00:00] local.CRITICAL: down')).toEqual({ level: 'error', laravel: true });
  });

  it('recognises Apache entries, with or without a module', () => {
    expect(classify('[Mon Nov 30 10:00:00.1 2026] [core:error] [pid 1] AH00126')).toEqual({ level: 'error', laravel: false });
    expect(classify('[Mon Nov 30 10:00:00.1 2026] [warn] something')).toEqual({ level: 'warning', laravel: false });
    expect(classify('[Mon Nov 30 10:00:00.1 2026] [mpm_winnt:notice] [pid 2] AH00455')).toEqual({ level: 'info', laravel: false });
    expect(classify('[Mon Nov 30 10:00:00.1 2026] [ssl:trace3] handshake')).toEqual({ level: 'debug', laravel: false });
  });

  it('recognises Nginx entries', () => {
    expect(classify('2026/12/22 10:00:00 [error] 1234#5678: *1 WSARecv() failed')).toEqual({ level: 'error', laravel: false });
    expect(classify('2026/12/22 10:00:00 [emerg] 1234#5678: bind() failed')).toEqual({ level: 'error', laravel: false });
    expect(classify('2026/12/22 10:00:00 [warn] 1234#5678: conflicting server name')).toEqual({ level: 'warning', laravel: false });
    expect(classify('2026/12/22 10:00:00 [notice] 1234#5678: signal process started')).toEqual({ level: 'info', laravel: false });
  });

  it('recognises MariaDB entries, with a one or two digit hour', () => {
    expect(classify('2026-12-22 10:00:00 0 [ERROR] Aborting')).toEqual({ level: 'error', laravel: false });
    expect(classify('2026-12-22  9:05:01 0 [Warning] Insecure')).toEqual({ level: 'warning', laravel: false });
    expect(classify('2026-12-22  9:05:01 12 [Note] ready')).toEqual({ level: 'info', laravel: false });
  });

  it('recognises MySQL entries', () => {
    expect(classify('2026-11-30T10:00:00.123456Z 0 [ERROR] [MY-010119] Aborting')).toEqual({ level: 'error', laravel: false });
    expect(classify('2026-11-30T10:00:00.123456Z 0 [Warning] [MY-011810] Insecure')).toEqual({ level: 'warning', laravel: false });
    expect(classify('2026-11-30T10:00:00.123456Z 0 [System] [MY-010116] Starting')).toEqual({ level: 'info', laravel: false });
  });

  it('recognises PHP errors but not their stack trace header', () => {
    expect(classify('PHP Fatal error:  Uncaught Error in x.php:3')).toEqual({ level: 'error', laravel: false });
    expect(classify('[30-Nov-2026 10:00:00 UTC] PHP Warning:  Undefined variable')).toEqual({ level: 'warning', laravel: false });
    expect(classify('PHP Deprecated:  old thing')).toEqual({ level: 'info', laravel: false });
    expect(classify('PHP Stack trace:')).toBeNull();
  });

  it("recognises Pilotlight's own log lines", () => {
    expect(classify('2026-12-01 14:03:22 ERROR panic on thread main')).toEqual({ level: 'error', laravel: false });
    expect(classify('2026-12-01 14:03:22 WARN  cannot save')).toEqual({ level: 'warning', laravel: false });
    expect(classify('2026-12-01 14:03:22 INFO  started')).toEqual({ level: 'info', laravel: false });
    expect(classify('2026-12-01 14:03:22 DEBUG detail')).toEqual({ level: 'debug', laravel: false });
    expect(classify('2026-12-01 14:03:22 started')).toBeNull();
  });

  it('recognises PostgreSQL entries (default log_line_prefix)', () => {
    expect(classify('2026-11-20 17:56:55.860 GMT [5048] ERROR:  invalid byte sequence for encoding "UTF8": 0xfc')).toEqual({ level: 'error', laravel: false });
    expect(classify('2026-11-20 17:59:36.052 GMT [30812] FATAL:  the database system is not yet accepting connections')).toEqual({ level: 'error', laravel: false });
    expect(classify('2026-11-20 17:59:37.763 GMT [10732] PANIC:  could not write to file')).toEqual({ level: 'error', laravel: false });
    expect(classify('2026-11-20 17:59:37.763 GMT [36128] WARNING:  there is no transaction in progress')).toEqual({ level: 'warning', laravel: false });
    expect(classify('2026-11-20 17:56:54.147 GMT [31628] LOG:  starting PostgreSQL 19.0 on x86_64-windows')).toEqual({ level: 'info', laravel: false });
    expect(classify('2026-11-20 17:56:54.147 GMT [31628] NOTICE:  table "x" does not exist, skipping')).toEqual({ level: 'info', laravel: false });
    expect(classify('2026-11-20 17:56:54.147 GMT [31628] DEBUG3:  shared memory')).toEqual({ level: 'debug', laravel: false });
    expect(classify('2026-11-20 17:59:36.052 GMT [30812] DETAIL:  Consistent recovery state has not been yet reached.')).toBeNull();
    expect(classify('postgres does not know where to find the "hosts" configuration file.')).toBeNull();
  });

  it('recognises Redis entries by their marker', () => {
    expect(classify('31628:M 20 Nov 2026 17:56:54.147 * Ready to accept connections tcp')).toEqual({ level: 'info', laravel: false });
    expect(classify('31628:M 20 Nov 2026 17:56:54.147 # Warning: no config file specified')).toEqual({ level: 'warning', laravel: false });
    expect(classify('31628:M 05 Nov 2026 17:56:54.147 . Accepted 127.0.0.1:50000')).toEqual({ level: 'debug', laravel: false });
    expect(classify('31628:M 20 Nov 2026 17:56:54.147 - verbose line')).toEqual({ level: 'info', laravel: false });
    expect(classify('31628:M 20 Nov 2026 17:56:54.147 plain text')).toBeNull();
  });

  it('attaches PostgreSQL DETAIL and HINT lines to the error they explain', () => {
    const entries = parseEntries([
      '2026-11-20 17:59:36.052 GMT [30812] FATAL:  the database system is not yet accepting connections',
      '2026-11-20 17:59:36.052 GMT [30812] DETAIL:  Consistent recovery state has not been yet reached.',
      '2026-11-20 17:59:37.000 GMT [30813] ERROR:  relation "x" does not exist',
      '2026-11-20 17:59:37.000 GMT [30813] HINT:  Perhaps you meant "y".',
    ]);
    expect(entries).toHaveLength(2);
    expect(entries[0]!.level).toBe('error');
    expect(entries[0]!.body).toHaveLength(1);
    expect(entries[1]!.body).toHaveLength(1);
  });

  it('leaves anything else alone', () => {
    expect(classify('just a line')).toBeNull();
    expect(classify('')).toBeNull();
  });
});

describe('parseEntries', () => {
  it('folds every line after a Laravel header into its entry, whatever it looks like', () => {
    const e = parseEntries([
      '[2026-11-30 10:00:00] local.ERROR: boom {"exception":"x"}',
      '[stacktrace]',
      '#0 /app/a.php(1): f()',
      'unindented context',
      '[2026-11-30 10:00:01] local.INFO: next',
    ]);
    expect(e).toHaveLength(2);
    expect(e[0]!.body).toEqual(['[stacktrace]', '#0 /app/a.php(1): f()', 'unindented context']);
    expect(e[1]).toMatchObject({ start: 4, level: 'info', body: [] });
  });

  it('folds a PHP stack trace and indented lines under the entry above', () => {
    const e = parseEntries(['PHP Fatal error:  Uncaught', 'PHP Stack trace:', 'PHP   1. {main}() x.php:0', '  thrown in x.php']);
    expect(e).toHaveLength(1);
    expect(e[0]!.body).toHaveLength(3);
  });

  it("folds the indented lines of a multi-line Pilotlight message into its entry", () => {
    const e = parseEntries([
      '2026-12-01 14:03:22 ERROR a',
      '                          b',
      '2026-12-01 14:03:23 INFO  next',
    ]);
    expect(e).toHaveLength(2);
    expect(e[0]).toMatchObject({ level: 'error', body: ['                          b'] });
  });

  it('keeps unknown lines as their own plain entries', () => {
    const e = parseEntries(['hello', 'world']);
    expect(e.map((x) => [x.start, x.level, x.head])).toEqual([
      [0, null, 'hello'],
      [1, null, 'world'],
    ]);
  });

  it('starts with a plain entry when an indented line has nothing above it', () => {
    expect(parseEntries(['  orphan'])[0]).toMatchObject({ level: null, head: '  orphan' });
  });
});

describe('filterEntries and countLevels', () => {
  const entries = parseEntries([
    '[2026-11-30 10:00:00] local.ERROR: database gone',
    '#0 trace mentioning Redis',
    '[2026-11-30 10:00:01] local.WARNING: slow query',
    '[2026-11-30 10:00:02] local.INFO: started',
  ]);

  it('filters by minimum level', () => {
    expect(filterEntries(entries, 'all', '')).toHaveLength(3);
    expect(filterEntries(entries, 'warning', '').map((e) => e.level)).toEqual(['error', 'warning']);
    expect(filterEntries(entries, 'error', '').map((e) => e.level)).toEqual(['error']);
  });

  it('drops plain entries once a level is chosen', () => {
    const mixed = parseEntries(['plain line', 'PHP Warning:  x']);
    expect(filterEntries(mixed, 'all', '')).toHaveLength(2);
    expect(filterEntries(mixed, 'warning', '')).toHaveLength(1);
  });

  it('searches heads and bodies, ignoring case and surrounding spaces', () => {
    expect(filterEntries(entries, 'all', '  redis ')).toHaveLength(1);
    expect(filterEntries(entries, 'all', 'SLOW')[0]!.level).toBe('warning');
    expect(filterEntries(entries, 'error', 'slow')).toHaveLength(0);
  });

  it('counts each level', () => {
    expect(countLevels(entries)).toEqual({ error: 1, warning: 1, info: 1, debug: 0 });
  });
});
