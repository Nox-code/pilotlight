import { describe, expect, it } from 'vitest';
import { copyForAi, HIDDEN, linesBefore, redact, shortenTrace, siteOfSource, type AiContext } from './aiCopy';
import { parseEntries } from './logparse';
import cases from './redact-cases.json';

describe('redact', () => {
  // shared with the Rust version, so the two can't drift apart
  it.each(cases.hide as [string, string][])('hides the secret in %s', (from, to) => {
    expect(redact(from)).toBe(to);
    expect(redact(to), 'redacting twice changes nothing').toBe(to);
  });

  it('takes the Windows user name out of paths', () => {
    expect(redact(String.raw`C:\Users\jane\code\a.php`)).toBe(String.raw`%USERPROFILE%\code\a.php`);
    expect(redact(String.raw`"C:\\Users\\jane\\code\\a.php"`)).toBe(String.raw`"%USERPROFILE%\\code\\a.php"`);
    expect(redact('C:/Users/jane/code/a.php')).toBe('%USERPROFILE%/code/a.php');
  });

  it.each(cases.keep)('leaves %s alone', (line) => {
    expect(redact(line)).toBe(line);
  });
});

describe('shortenTrace', () => {
  it('keeps short traces whole', () => {
    expect(shortenTrace(['#0 a', '#1 b'])).toEqual(['#0 a', '#1 b']);
  });

  it("keeps the project's own frames and earlier exceptions from a long one", () => {
    const vendor = (n: number) => `#${n} C:\\www\\shop\\vendor\\laravel\\x.php(1): y()`;
    const lines = Array.from({ length: 60 }, (_, i) => vendor(i));
    lines[40] = '#40 C:\\www\\shop\\app\\Http\\Shop.php(12): y()';
    lines[50] = '[previous exception] [object] (PDOException(code: 2002))';
    const out = shortenTrace(lines);
    expect(out.slice(0, 30)).toEqual(lines.slice(0, 30));
    expect(out.slice(30)).toEqual(['... (10 lines left out)', lines[40], '... (9 lines left out)', lines[50], '... (9 lines left out)']);
  });
});

describe('linesBefore', () => {
  it('gives the warnings and errors before an entry with a level', () => {
    const e = parseEntries(['2026-12-01 14:00:00 WARN  first', '2026-12-01 14:00:01 INFO  noise', '2026-12-01 14:00:02 ERROR boom', '2026-12-01 14:00:03 ERROR later']);
    expect(linesBefore(e, e[2]!)).toEqual(['2026-12-01 14:00:00 WARN  first']);
    expect(linesBefore(e, e[0]!)).toEqual([]);
  });

  it('gives the lines before plain output', () => {
    const e = parseEntries(['npm run dev', 'port 5173 is busy', 'exiting']);
    expect(linesBefore(e, e[2]!)).toEqual(['npm run dev', 'port 5173 is busy']);
  });
});

it('siteOfSource reads the site from the ids that have one', () => {
  expect(siteOfSource('site:shop:laravel.log')).toBe('shop');
  expect(siteOfSource('proc:shop:vite')).toBe('shop');
  expect(siteOfSource('share:shop')).toBe('shop');
  expect(siteOfSource('apache:error')).toBeNull();
  expect(siteOfSource('sched:shop')).toBeNull();
});

describe('copyForAi', () => {
  const ctx: AiContext = {
    from: 'shop.test',
    log: { label: 'laravel.log', path: 'C:\\Users\\jane\\www\\shop\\storage\\logs\\laravel.log' },
    site: { url: 'http://shop.test', path: 'C:\\Users\\jane\\www\\shop', laravel: true },
    php: '8.4.1',
    services: ['Apache 2.4.62 (running)'],
    pilotlight: '0.43.0',
  };

  it('builds the whole Markdown', () => {
    const e = parseEntries(['[2026-12-01 10:00:00] local.WARNING: slow', '[2026-12-01 10:00:01] local.ERROR: boom DB_PASSWORD=abc', '#0 app/a.php(1): b()']);
    expect(copyForAi(e[1]!, e, ctx)).toBe(
      [
        '## Error from shop.test',
        '',
        '- Site: http://shop.test (Laravel), in `%USERPROFILE%\\www\\shop`',
        '- Log: laravel.log, `%USERPROFILE%\\www\\shop\\storage\\logs\\laravel.log`',
        '- PHP: 8.4.1',
        '- Services: Apache 2.4.62 (running)',
        '- Local stack on Windows, run by Pilotlight 0.43.0',
        '',
        '```text',
        `[2026-12-01 10:00:01] local.ERROR: boom DB_PASSWORD=${HIDDEN}`,
        '#0 app/a.php(1): b()',
        '```',
        '',
        'Just before it in the same log:',
        '',
        '```text',
        '[2026-12-01 10:00:00] local.WARNING: slow',
        '```',
      ].join('\n'),
    );
  });

  it('uses a longer fence when the entry has one of its own', () => {
    const e = parseEntries(['a ``` b']);
    const out = copyForAi(e[0]!, e, { ...ctx, site: null, php: null, services: [], pilotlight: '' });
    expect(out).toContain('````text\na ``` b\n````');
    expect(out).not.toContain('PHP:');
  });
});
