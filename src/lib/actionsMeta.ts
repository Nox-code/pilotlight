import type { ActionDef, ActionScope, ActionStep } from './types';

/** Guard kinds the builder offers (mirrors src-tauri/src/actions/guards.rs). */
export interface GuardKind {
  key: string;
  label: string;
  /** What goes after the prefix: nothing, free text, a service, a tool, KEY=value, a version. */
  arg: 'none' | 'text' | 'service' | 'tool' | 'env' | 'version';
  placeholder?: string;
}

export const GUARD_KINDS: GuardKind[] = [
  { key: 'laravel', label: 'It is a Laravel app', arg: 'none' },
  { key: 'file', label: 'A file or folder exists', arg: 'text', placeholder: 'package.json' },
  { key: 'env', label: '.env has a value', arg: 'env', placeholder: 'DB_CONNECTION=mysql' },
  { key: 'service', label: 'A service is configured', arg: 'service' },
  { key: 'running', label: 'A service is running', arg: 'service' },
  { key: 'ext', label: 'PHP loads an extension', arg: 'text', placeholder: 'redis' },
  { key: 'php', label: 'PHP is at least', arg: 'version', placeholder: '8.3' },
  { key: 'tool', label: 'A tool is available', arg: 'tool' },
];

export const TOOLS = ['node', 'npm', 'composer', 'git'];

export function guardText(kind: GuardKind, arg: string, negate: boolean): string {
  const a = arg.trim();
  const body = kind.arg === 'none' ? kind.key : kind.key === 'php' ? `php>=${a}` : `${kind.key}:${a}`;
  return `${negate ? '!' : ''}${body}`;
}

/** "!running:mysql" -> "mysql is not running", for chips. */
export function describeGuard(text: string): string {
  const t = text.trim();
  const neg = t.startsWith('!');
  const g = neg ? t.slice(1).trim() : t;
  if (g === 'laravel') return neg ? 'not a Laravel app' : 'Laravel app';
  if (g.startsWith('php>=')) return neg ? `PHP older than ${g.slice(5)}` : `PHP ${g.slice(5)}+`;
  const [k, ...rest] = g.split(':');
  const v = rest.join(':');
  switch (k) {
    case 'file':
      return neg ? `no ${v}` : `${v} exists`;
    case 'env': {
      const [key, val] = v.split('=');
      return val === undefined ? `.env ${neg ? 'lacks' : 'sets'} ${key}` : `${key} ${neg ? '≠' : '='} ${val}`;
    }
    case 'service':
      return neg ? `no ${v} service` : `${v} configured`;
    case 'running':
      return neg ? `${v} not running` : `${v} running`;
    case 'ext':
      return neg ? `no ${v} extension` : `${v} extension`;
    case 'tool':
      return neg ? `no ${v}` : `${v} available`;
    default:
      return t;
  }
}

export const GLOBAL_VARS = ['root', 'home', 'php', 'php.dir', 'php.version', 'date', 'time'];
export const SITE_VARS = ['site.name', 'site.domain', 'site.path', 'site.url', 'site.public'];
export const SERVICE_VARS = ['service.name', 'service.port', 'service.bin', 'service.dir'];

export const VAR_HELP: Record<string, string> = {
  root: 'stack root folder',
  home: 'Pilotlight home folder',
  php: 'php.exe the action uses',
  'php.dir': 'its folder',
  'php.version': 'e.g. 8.4.27',
  date: 'YYYY-MM-DD when the run started',
  time: 'HHMMSS when the run started',
  'site.name': 'folder name',
  'site.domain': 'e.g. ally.test',
  'site.path': 'site folder',
  'site.url': 'http(s)://domain',
  'site.public': 'document root',
  'service.name': 'e.g. mysql',
  'service.port': 'its port',
  'service.bin': 'its executable',
  'service.dir': 'the executable’s folder',
};

export function placeholdersFor(def: ActionDef): { name: string; help: string }[] {
  const vars = [...GLOBAL_VARS, ...(def.scope === 'site' ? SITE_VARS : []), ...(def.scope === 'service' ? SERVICE_VARS : [])];
  return [
    ...vars.map((v) => ({ name: v, help: VAR_HELP[v] ?? '' })),
    ...(def.inputs ?? []).filter((i) => i.id).map((i) => ({ name: `input.${i.id}`, help: i.label || 'input' })),
  ];
}

export type StepKind = 'run' | 'script' | 'service' | 'open' | 'check';

export function stepKind(s: ActionStep): StepKind {
  if (s.script) return 'script';
  if (s.service) return 'service';
  if (s.open) return 'open';
  if (s.run) return 'run';
  return 'check';
}

export const STEP_KINDS: { kind: StepKind; label: string }[] = [
  { kind: 'run', label: 'Command' },
  { kind: 'service', label: 'Service' },
  { kind: 'script', label: 'Script' },
  { kind: 'open', label: 'Open' },
  { kind: 'check', label: 'Check only' },
];

export function stepTitle(s: ActionStep): string {
  if (s.label) return s.label;
  switch (stepKind(s)) {
    case 'script':
      return `Script ${s.script}`;
    case 'service':
      return s.service ? s.service.charAt(0).toUpperCase() + s.service.slice(1) : 'Service';
    case 'open':
      return `Open ${s.open}`;
    case 'run':
      return s.run ?? '';
    default:
      if (s.expect?.url) return `Check ${s.expect.url} answers`;
      if (s.expect?.port) return `Check port ${s.expect.port} is listening`;
      return 'Check files exist';
  }
}

/** One-line summary of a step's success checks. */
export function checksSummary(s: ActionStep): string {
  const e = s.expect ?? {};
  const parts: string[] = [];
  const k = stepKind(s);
  if (k === 'run' || k === 'script') {
    parts.push(e.any_exit ? 'any exit code' : `exit ${(e.exit?.length ? e.exit : [0]).join('/')}`);
  }
  if (k === 'service') parts.push(s.service?.startsWith('stop') ? 'stops' : 'is running');
  if (e.output_has?.length) parts.push(`output has ${e.output_has.map((x) => `"${x}"`).join(', ')}`);
  if (e.output_lacks?.length) parts.push(`output lacks ${e.output_lacks.map((x) => `"${x}"`).join(', ')}`);
  if (e.files?.length) parts.push(`${e.files.join(', ')} exist${e.files.length === 1 ? 's' : ''}`);
  if (e.port) parts.push(`port ${e.port} listens`);
  if (e.url) parts.push(`${e.url} answers`);
  return parts.join(' · ');
}

export function blankDef(scope: ActionScope = 'site'): ActionDef {
  return { label: '', scope, steps: [{ run: '' }] };
}

/** Kebab id from a label (mirrors id_from_label). */
export function idFromLabel(label: string): string {
  return label
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 64)
    .replace(/-+$/, '');
}

/** Drops empty optional fields so the TOML stays tidy (the backend skips defaults too). */
export function tidy(def: ActionDef): ActionDef {
  const clean = <T extends object>(o: T): T => {
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(o)) {
      if (v === undefined || v === null || v === '' || v === false || v === 0) continue;
      if (Array.isArray(v)) {
        const arr = v.map((x) => (typeof x === 'object' && x !== null ? clean(x) : x)).filter((x) => x !== '');
        if (arr.length) out[k] = arr;
        continue;
      }
      if (typeof v === 'object') {
        const c = clean(v as object);
        if (Object.keys(c).length) out[k] = c;
        continue;
      }
      out[k] = v;
    }
    return out as T;
  };
  const d = clean(def);
  d.scope = def.scope;
  d.label = def.label;
  d.steps = (def.steps ?? []).map((s) => clean(s));
  return d;
}

/** Step types for the "Add a step" menu: a short glyph and what each one does. */
export const STEP_KIND_INFO: Record<StepKind, { label: string; glyph: string; blurb: string }> = {
  run: { label: 'Command', glyph: '>_', blurb: 'Anything you would type in a terminal.' },
  service: { label: 'Service', glyph: '▶', blurb: 'Start, stop or restart a service, and wait for it.' },
  script: { label: 'Script', glyph: 'ps', blurb: 'A PowerShell file from the scripts folder.' },
  open: { label: 'Open', glyph: '↗', blurb: 'Open a URL in the browser or a folder in Explorer.' },
  check: { label: 'Check only', glyph: '✓', blurb: 'Wait for a URL, a port or a file without running anything.' },
};

/** A new step of each kind, with sensible defaults for the scope. */
export function newStep(kind: StepKind, scope: ActionScope, scripts: string[]): ActionStep {
  switch (kind) {
    case 'run':
      return { run: ' ' }; // a space until typed, else it reads back as a check step
    case 'service':
      return scope === 'service' ? { service: 'restart {service.name}' } : { label: 'Start MySQL', service: 'start mysql', only_if: ['!running:mysql'] };
    case 'script':
      return { script: scripts[0] ?? 'my-script' };
    case 'open':
      return { open: scope === 'site' ? '{site.url}' : '{root}' };
    case 'check':
      return { expect: { url: scope === 'site' ? '{site.url}' : '', wait: 15 } };
  }
}

/** Starting points on the Actions page; each opens the builder filled in. */
export const RECIPES: { glyph: string; title: string; blurb: string; sample: string; def: () => ActionDef }[] = [
  {
    glyph: '>_',
    title: 'A command on a site',
    blurb: 'Runs in the site folder with the stack’s PHP, Composer and Node on PATH.',
    sample: 'php artisan queue:restart',
    def: () => ({ label: '', scope: 'site', steps: [{ run: ' ' }] }),
  },
  {
    glyph: '▶',
    title: 'Start a service, then run',
    blurb: 'Starts MySQL first when it is not running, then runs your command.',
    sample: 'start mysql → php artisan migrate',
    def: () => ({
      label: '',
      scope: 'site',
      steps: [{ label: 'Start MySQL', service: 'start mysql', only_if: ['service:mysql', '!running:mysql'], expect: { wait: 60 } }, { run: ' ' }],
    }),
  },
  {
    glyph: '://',
    title: 'Wait for a URL',
    blurb: 'Passes once the address answers with a 2xx or 3xx status.',
    sample: '{site.url}',
    def: () => ({ label: '', scope: 'site', steps: [{ expect: { url: '{site.url}', wait: 15 } }] }),
  },
  {
    glyph: 'ps',
    title: 'Wrap a PowerShell script',
    blurb: 'Any .ps1 in the scripts folder, with Pilotlight’s variables set.',
    sample: 'my-script.ps1',
    def: () => ({ label: '', scope: 'global', steps: [{ script: 'my-script' }] }),
  },
];

/** "Passes when ..." in plain words, for the read view. */
export function passesText(s: ActionStep, serviceLabel: (name: string) => string = (n) => n): string[] {
  const e = s.expect ?? {};
  const k = stepKind(s);
  const out: string[] = [];
  if (k === 'run' || k === 'script') out.push(e.any_exit ? 'it finishes, whatever the exit code' : `it exits with ${(e.exit?.length ? e.exit : [0]).join(' or ')}`);
  if (k === 'service') {
    const name = (s.service ?? '').split(' ').slice(1).join(' ');
    out.push(`${name === '{service.name}' ? 'the service' : serviceLabel(name)} is ${s.service?.startsWith('stop') ? 'stopped' : 'running'}${e.wait ? ` (waits up to ${e.wait} s)` : ''}`);
  }
  for (const x of e.output_has ?? []) out.push(`the output has "${x}"`);
  for (const x of e.output_lacks ?? []) out.push(`the output never has "${x}"`);
  for (const x of e.files ?? []) out.push(`${x} exists`);
  if (e.port) out.push(`port ${e.port} is listening`);
  if (e.url) out.push(`${e.url} answers`);
  if (k !== 'service' && e.wait && (e.url || e.port || e.files?.length)) out[out.length - 1] += ` (keeps checking for ${e.wait} s)`;
  return out;
}

/** The validation problems that belong to `step N` / `input N` (1-based), without the prefix. */
export function problemsAt(problems: string[], what: 'step' | 'input', n: number): string[] {
  const p = `${what} ${n}: `;
  return problems.filter((x) => x.startsWith(p)).map((x) => x.slice(p.length));
}
