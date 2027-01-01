<script lang="ts">
  /** Doctor: checks the whole setup (read only) and offers a fix next to each finding that has one. */
  import { onMount, untrack } from 'svelte';
  import { api, errorMessage, isBusyError, isCmdError } from '../lib/api';
  import Button from '../lib/components/Button.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import StopOsServiceDialog from '../lib/components/StopOsServiceDialog.svelte';
  import { actions } from '../lib/stores/actions.svelte';
  import { nav, type View } from '../lib/stores/nav.svelte';
  import { php } from '../lib/stores/php.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { sites } from '../lib/stores/sites.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { DoctorCheck, DoctorFix, DoctorGroup, DoctorReport } from '../lib/types';

  const GROUPS: { id: DoctorGroup; label: string }[] = [
    { id: 'stack', label: 'Stack' },
    { id: 'php', label: 'PHP' },
    { id: 'network', label: 'Network' },
    { id: 'sites', label: 'Sites' },
  ];
  const PAGES: Partial<Record<View, string>> = { php: 'PHP', config: 'Config' };

  let report = $state<DoctorReport | null>(null);
  let error = $state<string | null>(null);
  let checking = $state(false);
  let fixing = $state<string | null>(null);
  let stopTarget = $state<{ name: string; label: string } | null>(null);

  const problems = $derived(report?.checks.filter((c) => c.level === 'problem').length ?? 0);
  const warnings = $derived(report?.checks.filter((c) => c.level === 'warning').length ?? 0);
  const count = (n: number, what: string) => `${n} ${what}${n === 1 ? '' : 's'}`;
  const headline = $derived(
    problems + warnings === 0 ? 'Everything looks right' : [problems && count(problems, 'problem'), warnings && count(warnings, 'warning')].filter(Boolean).join(' and '),
  );

  async function check() {
    if (checking) return;
    checking = true;
    try {
      report = await api.runDoctor();
      error = null;
    } catch (e) {
      error = errorMessage(e);
    } finally {
      checking = false;
    }
  }

  onMount(() => void check());

  // A fix that runs in a dialog of its own (an action, a PHP switch) reports there: check again after it.
  const elsewhere = $derived(actions.running || php.switching);
  let was = false;
  $effect(() => {
    const now = elsewhere;
    if (was && !now) untrack(() => void check());
    was = now;
  });

  function label(f: DoctorFix): string {
    switch (f.kind) {
      case 'open':
        return `Open ${PAGES[f.view as View] ?? f.view.charAt(0).toUpperCase() + f.view.slice(1)}`;
      case 'logs':
        return 'Open the log';
      case 'openFolder':
        return 'Open folder';
      case 'stopOsService':
        return `Stop service ${f.name}`;
      case 'applySites':
        return 'Apply';
      case 'trustCa':
        return 'Trust it';
      case 'switchPhp':
        return 'Switch again';
      case 'createPhpIni':
        return 'Create php.ini';
      case 'phpExtensions':
        return f.names.length === 1 ? 'Switch it on' : 'Switch them on';
      case 'startDatabase':
        return 'Start';
      case 'siteDatabase':
        return 'Create database';
      case 'siteMail':
        return 'Point at Mailpit';
      case 'appUrl':
        return 'Fix APP_URL';
      case 'generateAppKey':
        return 'Generate a key';
      case 'runAction':
        return f.id === 'composer-install' ? 'Composer install' : 'Set up';
    }
  }

  /** Runs a fix. Resolves to what to tell the user, or null when the fix reports for itself. */
  async function apply(c: DoctorCheck, f: DoctorFix): Promise<string | null> {
    switch (f.kind) {
      case 'applySites':
        await sites.apply();
        return null;
      case 'trustCa':
        await sites.setHttps(true);
        return null;
      case 'createPhpIni':
        await api.createPhpIni(f.folder, f.template);
        return 'Created php.ini, with the usual extensions on';
      case 'phpExtensions':
        for (const name of f.names) await api.setPhpExtension(f.folder, name, true);
        return `Switched on ${f.names.join(', ')}. Restart the web server for your sites to use ${f.names.length === 1 ? 'it' : 'them'}.`;
      case 'startDatabase':
        await api.startDatabaseServer(f.engine);
        void services.refresh();
        return null;
      case 'siteDatabase':
        return `Created the database ${await api.createSiteDatabase(f.site)}`;
      case 'siteMail':
        await api.fixSiteMail(f.site);
        return `${f.site} now sends its mail to Mailpit`;
      case 'appUrl':
        await api.fixAppUrl(f.site);
        return `Set APP_URL for ${f.site}. The old .env is in Pilotlight's backups.`;
      case 'generateAppKey': {
        // a new key makes anything encrypted with an old one unreadable: only while there is none
        const now = await api.runDoctor();
        if (!now.checks.some((x) => x.id === c.id)) return `${f.site} already has an app key`;
        const r = await api.runArtisan(f.site, 'key:generate');
        if (!r.ok) throw new Error(`php artisan key:generate failed: ${r.output.trim().split('\n').pop() ?? ''}`);
        return `Generated an app key for ${f.site}`;
      }
      default:
        return null;
    }
  }

  async function fix(c: DoctorCheck) {
    const f = c.fix;
    if (!f || fixing) return;
    // these go somewhere else, or ask first in a dialog of their own
    if (f.kind === 'open') return nav.go(f.view as View);
    if (f.kind === 'logs') return nav.showLogs(f.group);
    if (f.kind === 'stopOsService') {
      stopTarget = { name: f.name, label: f.label };
      return;
    }
    if (f.kind === 'openFolder') return void api.openPath(f.path).catch((e) => toasts.push('error', errorMessage(e)));
    fixing = c.id;
    try {
      if (f.kind === 'switchPhp') {
        await php.refresh();
        php.requestSwitch(f.folder);
        return;
      }
      if (f.kind === 'runAction') {
        const offer = (await api.actionOffers({ site: f.site })).find((o) => o.id === f.id);
        if (offer) actions.request(offer, { site: f.site }, f.site);
        else toasts.push('info', 'That action is hidden or gone. Show it again on the Actions page.');
        return;
      }
      const done = await apply(c, f);
      if (done) toasts.push('success', done);
      await check();
    } catch (e) {
      if (isBusyError(e)) toasts.push('info', 'Another operation is running, try again in a moment');
      else toasts.push(isCmdError(e) && e.kind === 'cancelled' ? 'info' : 'error', e instanceof Error ? e.message : errorMessage(e));
    } finally {
      fixing = null;
    }
  }

  const tone = { ok: 'text-ok', warning: 'text-warn', problem: 'text-danger' } as const;
  const word = { ok: 'OK', warning: 'Warning', problem: 'Problem' } as const;
</script>

{#if !report && error}
  <p class="text-danger" role="alert">The check failed: {error}</p>
  <div class="mt-3"><Button onclick={check}>Try again</Button></div>
{:else if !report}
  <p class="text-muted" role="status">Checking your setup...</p>
{:else}
  <div class="mx-auto flex max-w-3xl flex-col gap-6">
    <div class="flex flex-wrap items-start justify-between gap-4">
      <div role="status">
        <h2 class="text-lg font-semibold">{headline}</h2>
        <p class="mt-0.5 text-sm text-muted">Checking changes nothing. A fix only runs when you press its button.</p>
        {#if error}<p class="mt-1 text-sm text-danger">The last check failed: {error}</p>{/if}
      </div>
      <Button icon="restart" disabled={checking || fixing !== null} onclick={check}>{checking ? 'Checking...' : 'Check again'}</Button>
    </div>

    {#each GROUPS as g (g.id)}
      {const checks = $derived(report.checks.filter((c) => c.group === g.id))}
      {#if checks.length}
        <section aria-labelledby="doctor-{g.id}">
          <h3 id="doctor-{g.id}" class="mb-2 text-sm font-semibold text-muted">{g.label}</h3>
          <ul class="divide-y divide-line rounded-panel border border-line bg-card">
            {#each checks as c (c.id)}
              <li class="flex items-start gap-3 px-4 py-3" data-check={c.id} data-level={c.level}>
                <span class="mt-0.5 shrink-0 {tone[c.level]}"><Icon name={c.level === 'ok' ? 'check' : c.level === 'warning' ? 'alert' : 'x'} size={16} /></span>
                <div class="min-w-0 flex-1">
                  <p><span class="sr-only">{word[c.level]}: </span>{c.title}</p>
                  <p class="mt-0.5 text-sm break-words text-muted select-text">{c.detail}</p>
                </div>
                {#if c.fix}
                  <Button size="sm" disabled={fixing !== null || checking} onclick={() => fix(c)}>{fixing === c.id ? 'Working...' : label(c.fix)}</Button>
                {/if}
              </li>
            {/each}
          </ul>
        </section>
      {/if}
    {/each}
  </div>
{/if}

<StopOsServiceDialog
  target={stopTarget?.name ?? null}
  label={stopTarget?.label ?? ''}
  onclose={() => {
    stopTarget = null;
    void check();
  }}
/>
