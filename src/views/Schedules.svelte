<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage } from '../lib/api';
  import Banner from '../lib/components/Banner.svelte';
  import Button from '../lib/components/Button.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import ScheduleRow from '../lib/components/ScheduleRow.svelte';
  import { blankSchedule, schedules } from '../lib/stores/schedules.svelte';
  import { sites } from '../lib/stores/sites.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';

  onMount(() => {
    void schedules.refresh();
    if (!sites.state) void sites.refresh();
  });

  const st = $derived(schedules.state);
  const list = $derived(st?.schedules ?? []);
  const running = $derived(list.filter((s) => s.runningSince !== null).length);
  const failing = $derived(list.filter((s) => s.failing && !s.def.paused).length);

  // ---- Cronical (Laragon mode) ----
  const cron = $derived(st?.cronical ?? null);
  const importable = $derived((cron?.jobs ?? []).filter((j) => !j.error && !j.imported));
  let picked = $state<number[]>([]);
  let showCronical = $state(false);
  let busy = $state(false);
  function review() {
    showCronical = !showCronical;
    if (showCronical) picked = importable.map((j) => j.line);
  }

  async function importJobs() {
    busy = true;
    try {
      schedules.state = await api.importCronical(picked);
      toasts.push(
        'success',
        `Imported ${picked.length} Cronical job${picked.length === 1 ? '' : 's'}${cron?.running ? ', paused while Cronical still runs' : ''}`,
      );
      showCronical = false;
    } catch (e) {
      toasts.push('error', `Import: ${errorMessage(e)}`);
    } finally {
      busy = false;
    }
  }
  async function stopCronical() {
    busy = true;
    try {
      schedules.state = await api.stopCronical();
      toasts.push('success', 'Cronical is stopped. Resume the imported schedules when you are ready.');
    } catch (e) {
      toasts.push('error', `Stop Cronical: ${errorMessage(e)}`);
    } finally {
      busy = false;
    }
  }
</script>

{#if st === null && schedules.loadError}
  <EmptyState icon="clock" title="Could not read the schedules">
    <p>{schedules.loadError}</p>
    <div class="mt-3"><Button onclick={() => schedules.refresh()}>Try again</Button></div>
  </EmptyState>
{:else if st === null}
  <p class="text-muted" role="status">Reading schedules...</p>
{:else}
  <div class="mx-auto flex max-w-5xl flex-col gap-4">
    <div class="flex flex-wrap items-center gap-3">
      <p class="min-w-0 flex-1 text-sm text-muted">
        {#if list.length}
          {list.length} schedule{list.length === 1 ? '' : 's'}{running ? ` · ${running} running` : ''}{failing ? ` · ${failing} failing` : ''}. They run while
          Pilotlight is open, also hidden in the tray.
        {:else}
          Pilotlight runs commands and actions on a schedule while it is open, also hidden in the tray.
        {/if}
      </p>
      <Button variant="primary" icon="plus" onclick={() => schedules.edit(blankSchedule())}>New schedule</Button>
    </div>

    {#if cron && (importable.length || cron.running)}
      <Banner tone={cron.running ? 'warn' : 'info'} title={importable.length ? `Laragon's Cronical has ${importable.length} job${importable.length === 1 ? '' : 's'} Pilotlight can take over` : 'Cronical is still running'}>
        {#if cron.running}
          <p>
            Cronical runs its jobs too, so anything you import would run twice. Imported jobs start paused while it runs.
            {cron.service ? `It runs as the Windows service ${cron.service}: stop that in Services.` : ''}
          </p>
        {:else}
          <p>Import them to get a history, logs and failure alerts. Cronical is not running.</p>
        {/if}
        {#snippet actions()}
          {#if importable.length}<Button size="sm" onclick={review}>{showCronical ? 'Hide' : 'Review'}</Button>{/if}
          {#if cron.running && !cron.service}<Button size="sm" disabled={busy} onclick={stopCronical}>Stop Cronical</Button>{/if}
        {/snippet}
      </Banner>
      {#if showCronical}
        <section class="flex flex-col gap-2 rounded-panel border border-line bg-card px-4 py-3" aria-label="Cronical jobs">
          <p class="text-xs text-faint">From {cron.path} (read only)</p>
          <ul class="flex flex-col gap-1.5">
            {#each cron.jobs as j (j.line)}
              <li class="flex items-center gap-3 text-sm">
                <input
                  type="checkbox"
                  class="accent-accent"
                  aria-label="Import line {j.line}"
                  disabled={!!j.error || j.imported}
                  checked={picked.includes(j.line)}
                  onchange={(e) => (picked = e.currentTarget.checked ? [...picked, j.line] : picked.filter((l) => l !== j.line))}
                />
                <code class="w-32 shrink-0 text-xs">{j.expr}</code>
                <code class="min-w-0 flex-1 truncate text-xs text-muted" title={j.command}>{j.command}</code>
                <span class="w-56 shrink-0 text-right text-xs {j.error ? 'text-danger' : 'text-muted'}">{j.error ?? (j.imported ? 'imported already' : j.description)}</span>
              </li>
            {/each}
          </ul>
          <div class="flex justify-end">
            <Button variant="primary" size="sm" disabled={busy || !picked.length} onclick={importJobs}>Import {picked.length}</Button>
          </div>
        </section>
      {/if}
    {/if}

    {#if list.length}
      <ul class="divide-y divide-line rounded-panel border border-line bg-card px-4" aria-label="Schedules">
        {#each list as s (s.def.id)}
          <ScheduleRow {s} />
        {/each}
      </ul>
    {:else}
      <EmptyState icon="clock" title="Nothing is scheduled">
        <p>
          Run a command or an action every few seconds, minutes or hours, daily, weekly, or on a cron expression. Each run
          is kept with its output, and Pilotlight tells you when a schedule starts or stops failing.
        </p>
        <p class="mt-2 text-sm">Laravel sites can add the scheduler from their Tools panel on the Sites page.</p>
      </EmptyState>
    {/if}
  </div>
{/if}
