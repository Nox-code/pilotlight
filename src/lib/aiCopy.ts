/**
 * "Copy for AI": one log entry as Markdown an AI assistant can work from: the entry and its stack
 * trace, where it came from, the versions involved, and what the log said just before it.
 *
 * Everything from the log goes through `redact` first. It hides what looks like a secret, which is
 * not a promise that nothing private is left, so the message after copying says to check. Agents read
 * logs through the same rules in Rust (`util/redact.rs`): change both, and `redact-cases.json`.
 */
import type { LogEntry } from './logparse';

export const HIDDEN = '[hidden]';

/** Names whose value is a secret: `DB_PASSWORD=`, `"api_key":`, `'client_secret' =>`. Not plurals (`max_tokens`). */
const SECRET_NAME = String.raw`[\w-]*(?:password|passwd|passphrase|pwd|secret|token(?!s)|api[_-]?key|app[_-]?key|access[_-]?key|private[_-]?key|credential)[\w-]*`;
/** Values that say something about the problem and hide nothing (`using password: YES`). */
const PLAIN_VALUE = String.raw`(?:yes|no|true|false|null|none|empty)\b`;
const NAMED = new RegExp(
  String.raw`(${SECRET_NAME}\\*["']?\]?\s*(?:=>|=(?!>)|:(?!:))\s*)(?!\\*["']?(?:${PLAIN_VALUE}|\[hidden\]))(\\*"[^"\n]*"|\\*'[^'\n]*'|[^\s"',;&)}\]]+)`,
  'gi',
);
/** Calls that take a login or a secret. PHP 8.1 and older print their arguments in stack traces. */
const SECRET_CALL = /(PDO->__construct|PDO::connect|createPdoConnection|mysqli?(?:_connect|->__construct|->real_connect)|password_(?:hash|verify)|->(?:attempt|login|authenticate))\((.*)\)/gi;

/** `text` with passwords, tokens and keys hidden, and the Windows user name taken out of paths. */
export function redact(text: string): string {
  return (
    text
      .replace(/-----BEGIN ([A-Z ]*PRIVATE KEY)-----(?: \[hidden\]|[\s\S]*?(?:-----END \1-----|$))/g, `-----BEGIN $1----- ${HIDDEN}`)
      .replace(SECRET_CALL, (_, call: string, args: string) => {
        // the DSN says which server and database were tried; the login after it is what must go
        const kept = args.replace(/'[^']*'/g, (s) => (/^'(?:mysql|pgsql|sqlite|sqlsrv):/.test(s) ? s : `'${HIDDEN}'`));
        return `${call}(${kept})`;
      })
      .replace(/\b((?:set-)?cookie|(?:proxy-)?authorization)(\\*["']?\s*(?:=>|=(?!>)|:)\s*).+/gi, `$1$2${HIDDEN}`)
      .replace(/\b(bearer|basic)\s+[\w.~+/=-]{8,}/gi, `$1 ${HIDDEN}`)
      .replace(/([a-z][a-z0-9+.-]*:\/\/[^\s:/@]*):[^\s@/]+@/gi, `$1:${HIDDEN}@`)
      .replace(NAMED, (_, name: string, value: string) => {
        const quote = /^\\*["']/.exec(value)?.[0] ?? '';
        return `${name}${quote}${HIDDEN}${quote}`;
      })
      // secrets that give themselves away: Laravel's APP_KEY, JWTs, password hashes, well-known prefixes
      .replace(/base64:[A-Za-z0-9+/]{40,}=*/g, HIDDEN)
      .replace(/\beyJ[\w-]+\.[\w-]+\.[\w-]*/g, HIDDEN)
      .replace(/\$2[abxy]\$\d\d\$[./A-Za-z0-9]{53}|\$argon2\w*\$[^\s'",)]+/g, HIDDEN)
      .replace(/\b(?:sk|pk|rk)[-_][\w-]{16,}|\bgh[pousr]_\w{20,}|\bgithub_pat_\w{20,}|\bAKIA[0-9A-Z]{16}\b|\bxox[abprs]-[\w-]{10,}/g, HIDDEN)
      .replace(/\b[a-z]:(\\+|\/)users\1(?!public\b)[^\\/\s"':;]+/gi, '%USERPROFILE%')
  );
}

const TRACE_LINES = 30;
const TRACE_MAX = 80;
const LINE_MAX = 4000;

const clip = (line: string, max: number) => (line.length > max ? `${line.slice(0, max)}...` : line);

/** A frame in the project's own code (not `vendor`), or the start of an earlier exception. */
function worthKeeping(line: string): boolean {
  if (/previous exception|^Next /i.test(line)) return true;
  return /^\s*#\d+ .*\.php/.test(line) && !/[\\/]vendor[\\/]/.test(line);
}

/** The top of a long stack trace, plus the later lines that point at the project's own code. */
export function shortenTrace(lines: readonly string[]): string[] {
  const out: string[] = [];
  let kept = 0;
  let left = 0;
  const flush = () => {
    if (left) out.push(`... (${left} line${left === 1 ? '' : 's'} left out)`);
    left = 0;
  };
  lines.forEach((line, i) => {
    if (kept < TRACE_MAX && (i < TRACE_LINES || worthKeeping(line))) {
      flush();
      out.push(clip(line, LINE_MAX));
      kept++;
    } else {
      left++;
    }
  });
  flush();
  return out;
}

const BEFORE_LOOK_BACK = 50;

/**
 * What the log said just before `entry`: the last few warnings and errors, or, for output without
 * levels (Vite, a queue worker), the last few lines.
 */
export function linesBefore(entries: readonly LogEntry[], entry: LogEntry): string[] {
  const at = entries.findIndex((e) => e.start === entry.start);
  if (at <= 0) return [];
  const recent = entries.slice(Math.max(0, at - BEFORE_LOOK_BACK), at);
  const picked = entry.level === null ? recent.slice(-10) : recent.filter((e) => e.level === 'error' || e.level === 'warning').slice(-5);
  return picked.map((e) => clip(redact(e.head), 500));
}

/** A code block whose fence is longer than any run of backticks inside it. */
function block(text: string): string {
  const longest = Math.max(2, ...(text.match(/`+/g) ?? []).map((r) => r.length));
  const fence = '`'.repeat(longest + 1);
  return `${fence}text\n${text}\n${fence}`;
}

/** The site a log source belongs to (`site:<name>:...`, `proc:<name>:...`, `share:<name>`), if any. */
export function siteOfSource(id: string): string | null {
  return /^(?:site|proc|share):([^:]+)/.exec(id)?.[1] ?? null;
}

export interface AiContext {
  /** What wrote the log: a service's label or a site's domain. */
  from: string;
  log: { label: string; path: string };
  site: { url: string; path: string; laravel: boolean } | null;
  php: string | null;
  /** Services and their state, such as `Apache 2.4.62 (running)`. */
  services: string[];
  pilotlight: string;
}

/** The Markdown that goes on the clipboard. `entries` is the whole loaded log, whatever the filter. */
export function copyForAi(entry: LogEntry, entries: readonly LogEntry[], ctx: AiContext): string {
  const kind = entry.level === 'error' ? 'Error' : entry.level === 'warning' ? 'Warning' : 'Log entry';
  const facts = [
    ctx.site ? `Site: ${ctx.site.url}${ctx.site.laravel ? ' (Laravel)' : ''}, in \`${redact(ctx.site.path)}\`` : null,
    `Log: ${ctx.log.label}, \`${redact(ctx.log.path)}\``,
    ctx.php ? `PHP: ${ctx.php}` : null,
    ctx.services.length ? `Services: ${ctx.services.join(', ')}` : null,
    `Local stack on Windows, run by Pilotlight${ctx.pilotlight ? ` ${ctx.pilotlight}` : ''}`,
  ].filter((f) => f !== null);

  // redacted as one text, because a private key spans lines
  const lines = redact([entry.head, ...entry.body].join('\n')).split('\n');
  const text = [clip(lines[0]!, LINE_MAX), ...shortenTrace(lines.slice(1))].join('\n');
  const before = linesBefore(entries, entry);

  return [
    `## ${kind} from ${ctx.from}`,
    facts.map((f) => `- ${f}`).join('\n'),
    block(text),
    ...(before.length ? ['Just before it in the same log:', block(before.join('\n'))] : []),
  ].join('\n\n');
}
