<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage, isBusyError } from '../lib/api';
  import Button from '../lib/components/Button.svelte';
  import Dialog from '../lib/components/Dialog.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import { bytes, relTime } from '../lib/format';
  import { nav } from '../lib/stores/nav.svelte';
  import { stack } from '../lib/stores/stack.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { BackupDiff, BackupList, BackupVersion } from '../lib/types';

  let list = $state<BackupList | null>(null);
  let listError = $state<string | null>(null);
  let path = $state<string | null>(null);
  let id = $state<string | null>(null);
  let diff = $state<BackupDiff | null>(null);
  let diffError = $state<string | null>(null);
  let confirming = $state(false);
  let restoring = $state(false);
  let restoreError = $state<string | null>(null);
  /** The file the Config page asked for, when it has no backups yet. */
  let missing = $state<string | null>(null);

  const group = $derived(list?.groups.find((g) => g.path === path) ?? null);
  const version = $derived(group?.versions.find((v) => v.id === id) ?? null);

  onMount(() => void load());

  async function load() {
    try {
      list = await api.listBackups();
      listError = null;
    } catch (e) {
      listError = errorMessage(e);
      return;
    }
    const want = nav.historyFile;
    nav.historyFile = null;
    const same = (p: string) => p.toLowerCase() === want?.toLowerCase();
    const wanted = want ? list.groups.find((g) => same(g.path)) : undefined;
    missing = want && !wanted ? want : null;
    if (missing) return;
    const g = wanted ?? list.groups.find((x) => x.path === path) ?? list.groups[0];
    if (g) await chooseFile(g.path);
  }

  async function chooseFile(p: string) {
    missing = null;
    path = p;
    const first = list?.groups.find((g) => g.path === p)?.versions[0];
    if (first) await choose(first.id);
  }

  async function choose(next: string) {
    id = next;
    diff = null;
    diffError = null;
    restoreError = null;
    try {
      const d = await api.diffBackup(next);
      if (id === next) diff = d;
    } catch (e) {
      if (id === next) diffError = errorMessage(e);
    }
  }

  async function restore() {
    confirming = false;
    if (!version || !group) return;
    restoring = true;
    restoreError = null;
    const label = group.label;
    try {
      const r = await api.restoreBackup(version.id);
      toasts.push('success', r.restarted ? `${label} restored; ${r.restarted} restarted` : `${label} restored`);
      await load();
    } catch (e) {
      if (isBusyError(e)) toasts.push('info', 'Restore: another operation is running');
      else restoreError = errorMessage(e);
    } finally {
      restoring = false;
    }
  }

  async function openFolder() {
    if (!list) return;
    try {
      await api.openPath(list.folder);
    } catch (e) {
      toasts.push('error', errorMessage(e));
    }
  }

  const when = (ms: number) => new Date(ms).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
  const why = (v: BackupVersion) => (v.reason ? `Before ${v.reason}` : 'Reason not recorded');
  /** The folder a file is in, to tell two php.ini files apart. */
  const folderOf = (p: string) => p.split('\\').slice(-3, -1).join('\\');
  const lines = (n: number) => `${n} line${n === 1 ? '' : 's'}`;
</script>

{#if list === null && listError}
  <EmptyState icon="history" title="Could not read the backups">
    <p>{listError}</p>
    <div class="mt-3"><Button onclick={load}>Try again</Button></div>
  </EmptyState>
{:else if list === null}
  <p class="text-muted" role="status">Reading backups...</p>
{:else if list.groups.length === 0}
  <EmptyState icon="history" title="No earlier versions yet">
    Pilotlight keeps a copy of every config file before it changes it. They show up here, ready to compare and restore.
    {#if list.unknown > 0}
      <div class="mt-3"><Button icon="folder" onclick={openFolder}>Open the backups folder</Button></div>
    {/if}
  </EmptyState>
{:else}
  <div class="grid h-full min-h-0 grid-cols-[15rem_1fr] gap-4">
    <div class="flex min-h-0 flex-col gap-2">
      <Button size="sm" variant="ghost" icon="file" class="self-start" onclick={() => nav.go('config')}>Back to Config</Button>
      <nav aria-label="Files with history" class="flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto">
        {#each list.groups as g (g.path)}
          <button
            type="button"
            class="flex flex-col items-start rounded-ctl px-3 py-2 text-left transition-colors duration-150 {g.path === path && !missing
              ? 'bg-card-hi text-fg'
              : 'text-muted hover:bg-card hover:text-fg'}"
            aria-current={g.path === path && !missing ? 'true' : undefined}
            title={g.path}
            onclick={() => chooseFile(g.path)}
          >
            <span class="mono max-w-full truncate text-sm {g.exists ? '' : 'line-through'}">{g.label}</span>
            <span class="max-w-full truncate text-xs text-faint">{folderOf(g.path)}</span>
          </button>
        {/each}
      </nav>
      {#if list.unknown > 0}
        <p class="text-xs text-faint">
          {list.unknown} older backup{list.unknown === 1 ? '' : 's'} without a known origin.
          <button type="button" class="underline hover:text-fg" onclick={openFolder}>Open folder</button>
        </p>
      {/if}
    </div>

    {#if missing}
      <EmptyState icon="history" title="No earlier versions of this file yet">
        Pilotlight keeps one before it next changes <span class="mono break-all">{missing}</span>.
      </EmptyState>
    {:else if group}
      <section class="flex min-h-0 min-w-0 flex-col gap-3" aria-label={group.label}>
        <header class="flex flex-wrap items-center gap-3">
          <div class="min-w-0 flex-1">
            <h2 class="mono text-lg">{group.label}</h2>
            <p class="mono truncate text-xs text-faint select-text" title={group.path}>{group.path}</p>
          </div>
          <Button
            variant="primary"
            icon="history"
            disabled={!diff || diff.identical || restoring || stack.busy}
            onclick={() => (confirming = true)}
          >
            {restoring ? 'Restoring...' : 'Restore this version'}
          </Button>
        </header>

        <ul class="max-h-44 shrink-0 overflow-y-auto rounded-panel border border-line" aria-label="Versions">
          {#each group.versions as v (v.id)}
            <li class="border-b border-line last:border-b-0">
              <button
                type="button"
                class="flex w-full items-center gap-3 px-3 py-row text-left text-sm {v.id === id ? 'bg-card-hi text-fg' : 'text-muted hover:bg-card hover:text-fg'}"
                aria-pressed={v.id === id}
                onclick={() => choose(v.id)}
              >
                <span class="min-w-0 flex-1 truncate">{why(v)}</span>
                <span class="text-xs text-faint" title={relTime(v.ms)}>{when(v.ms)}</span>
                <span class="w-16 text-right text-xs text-faint">{bytes(v.size)}</span>
              </button>
            </li>
          {/each}
        </ul>

        {#if restoreError}
          <pre class="max-h-40 overflow-auto rounded-panel border border-danger/50 bg-danger-dim px-3 py-2 text-sm whitespace-pre-wrap text-danger select-text" role="alert">{restoreError}</pre>
        {/if}

        {#if diffError}
          <p class="text-danger" role="alert">{diffError}</p>
        {:else if !diff}
          <p class="text-muted" role="status">Comparing...</p>
        {:else if diff.identical}
          <p class="text-muted" role="status">The file is the same as this version.</p>
        {:else}
          <p class="text-sm text-muted" role="status">
            {#if !diff.exists}
              The file is gone. Restoring brings it back.
            {:else if diff.added + diff.removed === 0}
              Only the line endings differ.
            {:else}
              Restoring {[diff.added && `puts back ${lines(diff.added)}`, diff.removed && `takes out ${lines(diff.removed)}`].filter(Boolean).join(' and ')}.{diff.lineEndingsDiffer ? ' The line endings differ too.' : ''}
            {/if}
          </p>
          <!-- svelte-ignore a11y_no_noninteractive_tabindex (so the keyboard can scroll it) -->
          <div class="mono min-h-0 flex-1 overflow-auto rounded-panel border border-line bg-card py-2 text-xs leading-relaxed select-text" role="region" aria-label="Changes" tabindex="0">
            <div class="w-max min-w-full">
              {#each diff.rows as r, i (i)}
                {#if r.kind === 'gap'}
                  <div class="px-3 py-1 text-faint select-none">{lines(r.count)} unchanged</div>
                {:else}
                  <div class="px-3 whitespace-pre {r.kind === 'added' ? 'bg-ok-dim text-ok' : r.kind === 'removed' ? 'bg-danger-dim text-danger' : 'text-muted'}"><span class="select-none" aria-hidden="true">{r.kind === 'added' ? '+ ' : r.kind === 'removed' ? '- ' : '  '}</span>{#if r.kind !== 'same'}<span class="sr-only">{r.kind === 'added' ? 'Put back: ' : 'Taken out: '}</span>{/if}{r.text}</div>
                {/if}
              {/each}
            </div>
          </div>
        {/if}
      </section>
    {/if}
  </div>
{/if}

<Dialog open={confirming} title="Restore this version?" onclose={() => (confirming = false)}>
  {#if group && version}
    <p>
      <span class="mono">{group.label}</span> goes back to how it was on {when(version.ms)}.
      {group.exists ? 'The current file is backed up first. If a running service needs it, it may restart.' : 'The file is gone, so this creates it again.'}
    </p>
  {/if}
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (confirming = false)}>Cancel</Button>
    <Button variant="primary" onclick={restore}>Restore</Button>
  {/snippet}
</Dialog>
