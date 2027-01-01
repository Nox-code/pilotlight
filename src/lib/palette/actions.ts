import { api, errorMessage } from '../api';
import { nav, type View } from '../stores/nav.svelte';
import { monitor } from '../stores/monitor.svelte';
import { php } from '../stores/php.svelte';
import { profiles } from '../stores/profiles.svelte';
import { scripts as scriptRunner } from '../stores/scripts.svelte';
import { services } from '../stores/services.svelte';
import { sites } from '../stores/sites.svelte';
import { stack } from '../stores/stack.svelte';
import { toasts } from '../stores/toasts.svelte';
import { actions as actionRunner } from '../stores/actions.svelte';
import { checklist } from '../help/checklist.svelte';
import { searchEntries, VIEW_DOC } from '../help/docs';
import type { ActionOffer, AppConfig, ScriptInfo } from '../types';

export interface Action {
  id: string;
  label: string;
  group: string;
  hint?: string;
  /** Shown dimmed and ignored when run. */
  disabled?: boolean;
  /** More text to match on (a help section's body), ranked below matches on the label. */
  keywords?: string;
  run: () => void | Promise<void>;
}

export interface ActionContext {
  config: AppConfig | null;
  scripts: ScriptInfo[];
  /** Global actions. */
  globalOffers?: ActionOffer[];
  /** [site name, its actions] for every site. */
  siteOffers?: [string, ActionOffer[]][];
}

const VIEWS: { view: View; label: string }[] = [
  { view: 'dashboard', label: 'Dashboard' },
  { view: 'sites', label: 'Sites' },
  { view: 'databases', label: 'Databases' },
  { view: 'mail', label: 'Mail' },
  { view: 'actions', label: 'Actions' },
  { view: 'monitor', label: 'Monitor' },
  { view: 'logs', label: 'Logs' },
  { view: 'doctor', label: 'Doctor' },
  { view: 'php', label: 'PHP' },
  { view: 'config', label: 'Config files' },
  { view: 'history', label: 'Config history' },
  { view: 'setup', label: 'Setup' },
  { view: 'certificates', label: 'Certificates' },
  { view: 'settings', label: 'Settings' },
  { view: 'help', label: 'Help' },
];

async function open(target: string): Promise<void> {
  try {
    await api.openPath(target);
  } catch (e) {
    toasts.push('error', `Open ${target}: ${errorMessage(e)}`);
  }
}

export function buildActions(ctx: ActionContext = { config: null, scripts: [] }): Action[] {
  const out: Action[] = [];

  for (const v of VIEWS) {
    out.push({ id: `view:${v.view}`, label: `Go to ${v.label}`, group: 'Navigate', run: () => nav.go(v.view) });
  }
  out.push({ id: 'notifications', label: 'Show notifications', group: 'Navigate', run: () => toasts.open() });
  if (nav.view !== 'help') {
    out.push({ id: 'help:this', label: 'Help for this page', group: 'Help', run: () => nav.openHelp(VIEW_DOC[nav.view]) });
  }
  out.push({ id: 'help:checklist', label: 'Show the getting-started checklist', group: 'Help', run: () => (checklist.restore(), nav.go('dashboard')) });

  const busy = stack.busy;
  const laragonRunning = monitor.latest?.laragonRunning ?? false;
  const BUSY = 'busy, try again shortly';
  const busyHint = busy ? BUSY : undefined;

  out.push(
    {
      id: 'terminal',
      label: 'Open terminal (stack PHP on PATH)',
      group: 'Tools',
      run: async () => {
        try {
          await api.openTerminal();
        } catch (e) {
          toasts.push('error', `Terminal: ${errorMessage(e)}`);
        }
      },
    },
    {
      id: 'sites:apply',
      label: 'Apply sites (vhosts and hosts file)',
      group: 'Tools',
      hint: busyHint,
      disabled: busy,
      run: () => sites.apply(),
    },
    { id: 'all:start', label: 'Start all services', group: 'Services', hint: busyHint, disabled: busy, run: () => services.startAll() },
    { id: 'all:stop', label: 'Stop all services', group: 'Services', hint: busyHint, disabled: busy, run: () => services.stopAll() },
    { id: 'all:restart', label: 'Restart all services', group: 'Services', hint: busyHint, disabled: busy, run: () => services.restartAll() },
  );
  for (const s of services.list) {
    if (!s.enabled) continue;
    const hint = busy ? BUSY : services.statusOf(s.name)?.state;
    out.push(
      { id: `svc:start:${s.name}`, label: `Start ${s.label}`, group: 'Services', hint, disabled: busy, run: () => services.start(s.name) },
      { id: `svc:stop:${s.name}`, label: `Stop ${s.label}`, group: 'Services', hint, disabled: busy, run: () => services.stop(s.name) },
      { id: `svc:restart:${s.name}`, label: `Restart ${s.label}`, group: 'Services', hint, disabled: busy, run: () => services.restart(s.name) },
    );
  }

  for (const v of php.state?.versions ?? []) {
    const isActive = v.folder === php.state?.selected;
    const why = busy ? BUSY : !v.hasCgi ? 'no php-cgi.exe' : laragonRunning ? 'close Laragon first' : undefined;
    out.push({
      id: `php:${v.folder}`,
      label: `Switch PHP to ${v.version}`,
      group: 'PHP',
      hint: why ?? (isActive ? 'active' : v.folder),
      disabled: why !== undefined || isActive,
      run: () => php.requestSwitch(v.folder),
    });
  }

  for (const p of profiles.state?.profiles ?? []) {
    const why = busy ? BUSY : p.problems.length ? p.problems[0] : laragonRunning ? 'close Laragon first' : undefined;
    out.push({
      id: `profile:${p.profile.id}`,
      label: `Switch to profile ${p.profile.name}`,
      group: 'Profiles',
      hint: why ?? (p.active ? 'active' : `${p.changes.length} change${p.changes.length === 1 ? '' : 's'}`),
      disabled: why !== undefined || p.active,
      run: () => profiles.apply(p.profile.id),
    });
  }
  out.push({ id: 'profiles', label: 'Profiles: save the current stack, manage', group: 'Profiles', run: () => profiles.open() });

  out.push({
    id: 'nuke',
    label: 'Nuke the stack',
    group: 'Danger',
    hint: nav.nukeRunning ? 'running, select to reopen progress' : busy ? BUSY : 'kills every stack process under the root',
    disabled: busy && !nav.nukeRunning,
    run: () => {
      nav.nukeOpen = true;
    },
  });

  const c = ctx.config;
  if (c) {
    // Keyed by role: in portable mode root and home are the same path.
    const folders: [string, string, string][] = [
      ['root', 'Open stack root folder', c.root],
      ['home', 'Open Pilotlight home folder', c.home],
      ['services', 'Open services folder', c.servicesDir],
      ['scripts', 'Open scripts folder', c.scriptsDir],
      ['logs', 'Open logs folder', c.logsDir],
      ['backups', 'Open backups folder', c.backupsDir],
    ];
    for (const [role, label, path] of folders) {
      if (path === '') continue;
      out.push({ id: `open:${role}`, label, group: 'Folders', hint: path, run: () => open(path) });
    }
  }

  out.push({ id: 'app-log', label: "Open Pilotlight's own log", group: 'Pilotlight', hint: 'pilotlight.log', run: () => nav.showLogs('pilotlight') });

  out.push({ id: 'reload', label: 'Reload service manifests', group: 'Pilotlight', run: async () => {
    await services.refresh();
  } });

  for (const o of ctx.globalOffers ?? []) {
    out.push({
      id: `action:${o.id}`,
      label: o.label,
      group: o.group || 'Actions',
      hint: o.available ? o.description || undefined : o.reason ?? undefined,
      disabled: !o.available,
      run: () => actionRunner.request(o),
    });
  }
  const tld = ctx.config?.prefs.sitesTld ?? 'test';
  for (const [site, offers] of ctx.siteOffers ?? []) {
    for (const o of offers.filter((x) => x.available)) {
      out.push({
        id: `action:${o.id}:${site}`,
        label: `${o.label}: ${site}.${tld}`,
        group: o.group || 'Site actions',
        hint: o.description || undefined,
        run: () => actionRunner.request(o, { site }, `${site}.${tld}`),
      });
    }
  }

  for (const s of ctx.scripts) {
    out.push({
      id: `script:${s.name}`,
      label: `Run script ${s.name}`,
      group: 'Scripts',
      hint: s.description ?? undefined,
      run: () => scriptRunner.run(s.name),
    });
  }

  // Help topics last, so actions win a tie: every guide and each of its sections.
  for (const e of searchEntries()) {
    out.push({ id: `doc:${e.slug}#${e.anchor ?? ''}`, label: e.label, group: 'Help', keywords: e.text, run: () => nav.openHelp(e.slug, e.anchor) });
  }
  return out;
}

/** Lower is better; null means no match. Substring beats subsequence; earlier beats later. */
export function matchScore(text: string, query: string): number | null {
  const q = query.trim().toLowerCase();
  if (q === '') return 0;
  const t = text.toLowerCase();
  const at = t.indexOf(q);
  if (at >= 0) return at;
  let ti = 0;
  for (const ch of q) {
    if (ch === ' ') continue;
    ti = t.indexOf(ch, ti);
    if (ti < 0) return null;
    ti++;
  }
  return 1000 + ti;
}

export function filterActions(actions: Action[], query: string): Action[] {
  const scored: { a: Action; score: number; i: number }[] = [];
  const q = query.trim().toLowerCase();
  actions.forEach((a, i) => {
    // Help topics: hidden until you type, plain substring matches only, and after the commands
    // that match the same way (a guide titled "PHP" must not push "Go to PHP" down)
    if (a.group === 'Help' && a.id.startsWith('doc:')) {
      if (q === '') return;
      const at = a.label.toLowerCase().indexOf(q);
      if (at >= 0) scored.push({ a, score: 500 + at, i });
      else if (a.keywords?.includes(q)) scored.push({ a, score: 800, i });
      return;
    }
    const score = matchScore(`${a.label} ${a.group}`, query);
    if (score !== null) scored.push({ a, score, i });
  });
  scored.sort((x, y) => x.score - y.score || x.i - y.i);
  return scored.map((s) => s.a);
}
