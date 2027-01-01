<script lang="ts">
  import { api, errorMessage } from '../api';
  import { nav } from '../stores/nav.svelte';
  import { services } from '../stores/services.svelte';
  import { sites } from '../stores/sites.svelte';
  import { stack } from '../stores/stack.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { Site } from '../types';
  import ActionButtons from './ActionButtons.svelte';
  import ArtisanPanel from './ArtisanPanel.svelte';
  import ScheduleRow from './ScheduleRow.svelte';
  import SiteRedis from './SiteRedis.svelte';
  import SiteShare from './SiteShare.svelte';
  import { blankSchedule, schedules } from '../stores/schedules.svelte';
  import type { SchedulePreset } from '../types';
  import { formatRestartOn, parseRestartOn } from '../restartOn';
  import Button from './Button.svelte';
  import StatusDot from './StatusDot.svelte';

  interface Props {
    site: Site;
  }
  let { site }: Props = $props();

  const PRESETS = [
    { label: 'Vite', command: 'npm run dev', laravel: false },
    { label: 'Queue worker', command: 'php artisan queue:work', laravel: true },
    { label: 'Scheduler', command: 'php artisan schedule:work', laravel: true },
    { label: 'Reverb', command: 'php artisan reverb:start', laravel: true },
  ];
  const presets = $derived(
    PRESETS.filter((p) => (site.laravel || !p.laravel) && !site.procs.some((x) => x.command === p.command)),
  );

  // ---- schedules ----
  const siteSchedules = $derived(schedules.forSite(site.name));
  let schedPresets = $state<SchedulePreset[]>([]);
  $effect(() => {
    void schedules.version; // "scheduled already" after a save
    const name = site.name;
    let stale = false;
    api.schedulePresets(name).then(
      (p) => {
        if (!stale) schedPresets = p;
      },
      () => {
        if (!stale) schedPresets = [];
      },
    );
    return () => (stale = true);
  });
  const schedPresetsShown = $derived(schedPresets.filter((p) => p.reason !== 'it is scheduled already'));

  let customLabel = $state('');
  let customCommand = $state('');
  let busy = $state(false);

  const stateOf = (key: string) => services.statusOf(key)?.state ?? 'stopped';

  async function edit(label: string, fn: () => Promise<import('../types').SitesState>) {
    busy = true;
    try {
      sites.state = await fn();
    } catch (e) {
      toasts.push('error', `${label}: ${errorMessage(e)}`);
    } finally {
      busy = false;
    }
  }

  function add(label: string, command: string) {
    void edit('Add process', () => api.addSiteProc(site.name, label, command, false)).then(() => {
      customLabel = '';
      customCommand = '';
    });
  }
</script>

<div class="flex flex-col gap-3 border-t border-line bg-surface/40 px-5 py-4">
  <SiteShare {site} />
  <div class="border-t border-line"></div>
  <ActionButtons target={{ site: site.name }} where={site.domain} />
  <div class="border-t border-line"></div>
  {#if site.laravel}
    <SiteRedis {site} />
    <ArtisanPanel {site} />
    <div class="border-t border-line"></div>
  {/if}
  <span class="text-sm text-muted">Processes</span>
  {#if site.procs.length}
    <ul class="flex flex-col gap-1.5" aria-label="Processes for {site.domain}">
      {#each site.procs as p (p.id)}
        {const st = $derived(stateOf(p.key))}
        {const up = $derived(st === 'running' || st === 'starting' || st === 'stopping')}
        <li class="flex flex-col gap-1">
          <div class="flex items-center gap-3">
            <StatusDot state={st} />
            <span class="w-32 shrink-0 font-medium">{p.label}</span>
            <code class="min-w-0 flex-1 truncate text-xs text-faint" title={p.command}>{p.command}</code>
            <label class="flex items-center gap-1.5 text-xs text-muted" title="Also start this when you press Start all">
              <input
                type="checkbox"
                class="size-3.5 accent-accent"
                checked={p.withStartAll}
                disabled={busy}
                onchange={(e) => edit('Process', () => api.setSiteProcStartAll(site.name, p.id, e.currentTarget.checked))}
              />
              With Start all
            </label>
            <Button size="sm" variant="ghost" icon="logs" onclick={() => nav.showLogs(`site:${site.name}`, p.log.id)}>Output</Button>
            {#if up}
              <Button size="sm" icon="stop" disabled={st === 'stopping' || stack.busy} onclick={() => services.stop(p.key)}>Stop</Button>
            {:else}
              <Button size="sm" variant="primary" icon="play" disabled={stack.busy} onclick={() => services.start(p.key)}>Start</Button>
            {/if}
            <Button
              size="sm"
              variant="ghost"
              icon="x"
              aria-label="Remove {p.label}"
              disabled={busy || stack.busy}
              onclick={() => edit('Remove process', () => api.removeSiteProc(site.name, p.id))}
            />
          </div>
          {#if st === 'crashed' && services.statusOf(p.key)?.lastError}
            <p class="pl-6 text-xs text-danger">{services.statusOf(p.key)?.lastError}</p>
          {/if}
          <div class="flex items-center gap-2 pl-6 text-xs text-muted">
            <label for="restart-on-{site.name}-{p.id}" class="shrink-0" title="Restart this process when a file matching one of these patterns changes. Patterns are relative to the site folder; ** is any folder, * any name.">
              Restart when these change
            </label>
            <input
              id="restart-on-{site.name}-{p.id}"
              class="h-6 min-w-0 flex-1 rounded-ctl border border-line bg-card px-2 text-xs text-fg placeholder:text-faint"
              placeholder="e.g. app/**/*.php, .env"
              value={formatRestartOn(p.restartOn)}
              disabled={busy}
              onchange={(e) =>
                edit('Restart on change', () => api.setSiteProcRestartOn(site.name, p.id, parseRestartOn(e.currentTarget.value)))}
            />
          </div>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="text-sm text-muted">
      Run the site's dev tools from here: they get this site's PHP, stop when Pilotlight quits, and their output goes to the log viewer.
    </p>
  {/if}

  <div class="flex flex-wrap items-center gap-2">
    {#each presets as p (p.command)}
      <Button size="sm" disabled={busy} onclick={() => add(p.label, p.command)} title={p.command}>+ {p.label}</Button>
    {/each}
    <form
      class="flex flex-1 items-center gap-2"
      onsubmit={(e) => {
        e.preventDefault();
        if (customCommand.trim()) add(customLabel, customCommand);
      }}
    >
      <label class="sr-only" for="proc-label-{site.name}">Name</label>
      <input
        id="proc-label-{site.name}"
        class="h-control-sm w-32 rounded-ctl border border-line bg-card px-2 text-sm text-fg placeholder:text-faint"
        placeholder="Name"
        bind:value={customLabel}
      />
      <label class="sr-only" for="proc-cmd-{site.name}">Command</label>
      <input
        id="proc-cmd-{site.name}"
        class="mono h-control-sm min-w-40 flex-1 rounded-ctl border border-line bg-card px-2 text-sm text-fg placeholder:text-faint"
        placeholder="Any command, e.g. php artisan horizon"
        spellcheck="false"
        bind:value={customCommand}
      />
      <Button size="sm" type="submit" disabled={busy || !customCommand.trim()}>Add</Button>
    </form>
  </div>

  <div class="border-t border-line"></div>
  <span class="text-sm text-muted">Schedules</span>
  {#if siteSchedules.length}
    <ul class="flex flex-col divide-y divide-line" aria-label="Schedules for {site.domain}">
      {#each siteSchedules as sch (sch.def.id)}
        <ScheduleRow s={sch} showPlace={false} />
      {/each}
    </ul>
  {:else}
    <p class="text-sm text-muted">Run a command or an action on this site every few minutes, daily or weekly. Each run is kept with its output.</p>
  {/if}
  <div class="flex flex-wrap items-center gap-2">
    {#each schedPresetsShown as p (p.id)}
      <Button
        size="sm"
        disabled={!p.available}
        title={p.available ? p.explain : `Not available: ${p.reason}`}
        onclick={() => schedules.save(p.def)}>+ {p.label}</Button
      >
      {#if !p.available}<span class="text-xs text-danger">{p.label}: {p.reason}</span>{/if}
    {/each}
    <Button size="sm" variant="ghost" icon="plus" onclick={() => schedules.edit(blankSchedule(site.name))}>New schedule</Button>
  </div>
  {#if schedPresetsShown.some((p) => p.id === 'laravel-schedule-run' && p.available)}
    <p class="text-xs text-faint">{schedPresetsShown.find((p) => p.id === 'laravel-schedule-run')?.explain}</p>
  {/if}
</div>
