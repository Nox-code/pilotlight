<script lang="ts">
  import { api, errorMessage } from '../api';
  import { duration, formatWhen, relative } from '../scheduleForm';
  import { nav } from '../stores/nav.svelte';
  import { schedules } from '../stores/schedules.svelte';
  import type { RunRecord, ScheduleInfo } from '../types';
  import Button from './Button.svelte';
  import MoreMenu, { type MenuItem } from './MoreMenu.svelte';

  interface Props {
    s: ScheduleInfo;
    /** Show where it runs (the global list); a site's own list leaves it out. */
    showPlace?: boolean;
  }
  let { s, showPlace = true }: Props = $props();

  // a clock for "in 20 s" / "3 min ago"
  let now = $state(Date.now());
  $effect(() => {
    const t = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(t);
  });

  const running = $derived(s.runningSince !== null);
  const dot = $derived(
    running ? 'bg-accent animate-breathe' : s.problem ? 'bg-danger' : s.def.paused ? 'bg-faint' : s.failing ? 'bg-danger' : s.last ? 'bg-ok' : 'bg-faint',
  );
  const status = $derived(
    running ? 'running' : s.problem ? 'cannot run' : s.def.paused ? 'paused' : s.failing ? 'failing' : s.last ? 'working' : 'not run yet',
  );

  const OUTCOME: Record<RunRecord['outcome'], string> = { ok: 'OK', failed: 'Failed', timeout: 'Timed out', cancelled: 'Stopped' };

  let showHistory = $state(false);
  let history = $state<RunRecord[] | null>(null);
  let historyError = $state<string | null>(null);
  $effect(() => {
    if (!showHistory) return;
    void schedules.version;
    api.scheduleHistory(s.def.id).then(
      (h) => {
        history = h;
        historyError = null;
      },
      (e) => (historyError = errorMessage(e)),
    );
  });

  const menu = $derived<MenuItem[]>([
    { label: 'Edit', icon: 'pencil', onclick: () => schedules.edit(s.def) },
    { label: showHistory ? 'Hide the history' : 'Show the history', icon: 'clock', onclick: () => (showHistory = !showHistory) },
    { label: 'Delete', icon: 'trash', danger: true, onclick: () => void schedules.remove(s.def.id, s.def.label) },
  ]);
</script>

<li class="flex flex-col gap-1.5 py-2.5">
  <div class="flex items-center gap-3">
    <span class="inline-block size-[9px] shrink-0 rounded-full {dot}" role="img" aria-label={status} title={status}></span>
    <div class="flex min-w-0 flex-1 flex-col">
      <div class="flex min-w-0 items-baseline gap-2">
        <span class="truncate font-medium">{s.def.label}</span>
        <span class="shrink-0 text-sm text-muted">{s.description}</span>
        {#if showPlace}<span class="shrink-0 rounded-full bg-card-hi px-2 py-px text-xs text-muted">{s.place}</span>{/if}
      </div>
      <code class="truncate text-xs text-faint" title={s.what}>{s.what}</code>
    </div>
    <div class="flex w-44 shrink-0 flex-col text-right text-xs">
      {#if running}
        <span class="text-accent">Running for {relative(s.runningSince ?? now, now).replace(' ago', '')}</span>
      {:else if s.problem}
        <span class="text-danger">{s.problem}</span>
      {:else if s.def.paused}
        <span class="text-muted">Paused</span>
      {:else if s.nextRuns[0]}
        <span class="text-muted" title="Then {s.nextRuns.slice(1).map((t) => formatWhen(t)).join(', ')}">Next {formatWhen(s.nextRuns[0])} ({relative(s.nextRuns[0], now)})</span>
      {/if}
      {#if s.last}
        <span class={s.last.outcome === 'ok' ? 'text-ok' : s.last.outcome === 'cancelled' ? 'text-muted' : 'text-danger'} title={s.last.error ?? ''}>
          {OUTCOME[s.last.outcome]} {relative(s.last.started, now)} · {duration(s.last.millis)}
        </span>
      {/if}
    </div>
    <Button size="sm" variant="ghost" icon="logs" onclick={() => nav.showLogs('schedules', s.log.id)}>Output</Button>
    {#if running}
      <Button size="sm" icon="stop" onclick={() => schedules.cancel(s.def.id)}>Stop</Button>
    {:else}
      <Button size="sm" icon="play" disabled={!!s.problem} title={s.problem ?? 'Run it now, once'} onclick={() => schedules.runNow(s.def.id, s.def.label)}>Run now</Button>
    {/if}
    <Button size="sm" variant="ghost" onclick={() => schedules.setPaused(s.def.id, s.def.label, !s.def.paused)}>{s.def.paused ? 'Resume' : 'Pause'}</Button>
    <MoreMenu label="More for {s.def.label}: edit, history, delete" items={menu} />
  </div>
  {#if s.failing && s.last?.error && !running}
    <p class="pl-6 text-xs text-danger">{s.last.error}</p>
  {/if}
  {#if s.skipped}
    <p class="pl-6 text-xs text-muted">{s.skipped} run{s.skipped === 1 ? ' was' : 's were'} skipped since Pilotlight started because the previous one was still going.</p>
  {/if}
  {#if showHistory}
    <div class="ml-6 rounded-ctl border border-line bg-surface/60 px-3 py-2">
      {#if historyError}
        <p class="text-sm text-danger">{historyError}</p>
      {:else if !history}
        <p class="text-sm text-muted">Loading…</p>
      {:else if !history.length}
        <p class="text-sm text-muted">No runs yet.</p>
      {:else}
        <table class="w-full text-left text-xs">
          <thead class="text-faint">
            <tr><th class="py-1 font-normal">Started</th><th class="font-normal">Result</th><th class="font-normal">Took</th><th class="font-normal">Exit</th><th class="font-normal">Why</th></tr>
          </thead>
          <tbody>
            {#each history as r (r.started)}
              <tr class="border-t border-line/60">
                <td class="mono py-1 pr-3 whitespace-nowrap">{formatWhen(r.started, now, true)}{r.trigger !== 'schedule' ? ` (${r.trigger})` : ''}</td>
                <td class="pr-3 {r.outcome === 'ok' ? 'text-ok' : r.outcome === 'cancelled' ? 'text-muted' : 'text-danger'}">{OUTCOME[r.outcome]}</td>
                <td class="pr-3 whitespace-nowrap">{duration(r.millis)}</td>
                <td class="mono pr-3">{r.code ?? '–'}</td>
                <td class="max-w-0 truncate text-muted" title={r.error ?? ''}>{r.error ?? ''}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {/if}
    </div>
  {/if}
</li>
