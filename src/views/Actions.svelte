<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage } from '../lib/api';
  import ActionEditor from '../lib/components/actions/ActionEditor.svelte';
  import Button from '../lib/components/Button.svelte';
  import Dialog from '../lib/components/Dialog.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import { actions } from '../lib/stores/actions.svelte';
  import { scripts as scriptRunner } from '../lib/stores/scripts.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { ActionDef, ActionInfo, ActionScope, ScriptInfo } from '../lib/types';

  let list = $state<ActionInfo[] | null>(null);
  let loadError = $state<string | null>(null);
  let scriptList = $state<ScriptInfo[]>([]);
  let actionsDir = $state('');
  let scriptsDir = $state('');
  let filter = $state('');
  let showHidden = $state(false);

  /** The editor: an existing action by id, or a new one from `seed`. */
  let selected = $state<string | null>(null);
  let seed = $state<ActionDef | null>(null);
  let editorKey = $state(0);

  async function load() {
    try {
      list = await api.listActions();
      loadError = null;
    } catch (e) {
      loadError = errorMessage(e);
    }
  }

  onMount(() => {
    void load();
    api.listScripts().then(
      (s) => (scriptList = s),
      () => {},
    );
    api.getConfig().then(
      (c) => {
        actionsDir = c.actionsDir;
        scriptsDir = c.scriptsDir;
      },
      () => {},
    );
  });

  // reload when an action was saved elsewhere or a run finished
  let seenVersion = actions.version;
  $effect(() => {
    const v = actions.version;
    if (v !== seenVersion) {
      seenVersion = v;
      void load();
    }
  });

  const current = $derived(selected && selected !== 'new' ? (list?.find((a) => a.id === selected) ?? null) : null);
  const groups = $derived([...new Set((list ?? []).map((a) => a.def?.group).filter((g): g is string => !!g))].sort());
  const shown = $derived(
    (list ?? []).filter((a) => {
      if (a.hidden && !showHidden) return false;
      const q = filter.trim().toLowerCase();
      return !q || `${a.id} ${a.def?.label ?? ''} ${a.def?.group ?? ''}`.toLowerCase().includes(q);
    }),
  );
  const grouped = $derived.by(() => {
    const m = new Map<string, ActionInfo[]>();
    for (const a of shown) {
      const g = a.def?.group || (a.def ? 'Other' : 'Broken files');
      m.set(g, [...(m.get(g) ?? []), a]);
    }
    return [...m.entries()];
  });
  const hiddenCount = $derived((list ?? []).filter((a) => a.hidden).length);

  function open(id: string) {
    selected = id;
    seed = null;
    editorKey++;
  }
  function startNew(def: ActionDef | null = null) {
    selected = 'new';
    seed = def;
    editorKey++;
  }

  const SCOPE: Record<ActionScope, string> = { global: 'Kiln', site: 'Site', service: 'Service' };

  // import (paste TOML)
  let importOpen = $state(false);
  let importText = $state('');
  let importError = $state<string | null>(null);
  async function doImport() {
    try {
      const [def, problems] = await api.actionFromToml(importText);
      importOpen = false;
      importText = '';
      importError = null;
      startNew(def);
      if (problems.length) toasts.push('info', `Imported with ${problems.length} problem${problems.length === 1 ? '' : 's'} to fix before saving`);
    } catch (e) {
      importError = errorMessage(e);
    }
  }

  async function openFolder(path: string) {
    try {
      await api.openPath(path);
    } catch (e) {
      toasts.push('error', errorMessage(e));
    }
  }
</script>

{#if list === null && loadError}
  <EmptyState icon="bolt" title="Could not read actions">
    <p>{loadError}</p>
    <div class="mt-3"><Button onclick={load}>Try again</Button></div>
  </EmptyState>
{:else if list === null}
  <p class="text-muted" role="status">Loading actions...</p>
{:else}
  <div class="mx-auto grid max-w-6xl grid-cols-[18rem_1fr] gap-5">
    <aside class="flex min-w-0 flex-col gap-3">
      <div class="flex items-center gap-2">
        <Button variant="primary" icon="plus" onclick={() => startNew()}>New action</Button>
        <Button variant="ghost" onclick={() => (importOpen = true)}>Import</Button>
      </div>
      <label class="sr-only" for="action-filter">Filter actions</label>
      <input
        id="action-filter"
        class="h-8 rounded-ctl border border-line bg-card px-2.5 text-sm placeholder:text-faint"
        placeholder="Filter {list.length} actions"
        bind:value={filter}
      />
      <nav class="flex flex-col gap-3" aria-label="Actions">
        {#each grouped as [group, items] (group)}
          <div class="flex flex-col gap-0.5">
            <span class="px-2 text-xs font-medium tracking-wide text-faint uppercase">{group}</span>
            {#each items as a (a.id)}
              <button
                type="button"
                class="flex items-center gap-2 rounded-ctl px-2 py-1.5 text-left text-sm transition-colors {selected === a.id
                  ? 'bg-card text-fg'
                  : 'text-muted hover:bg-card/60 hover:text-fg'} {a.hidden ? 'opacity-50' : ''}"
                aria-current={selected === a.id ? 'true' : undefined}
                onclick={() => open(a.id)}
              >
                <span class="min-w-0 flex-1 truncate">{a.def?.label ?? `${a.id}.toml`}</span>
                {#if a.error || a.problems.length}
                  <span class="text-danger" title={a.error ?? a.problems.join('\n')}><Icon name="alert" size={13} /></span>
                {/if}
                {#if a.source !== 'builtin'}
                  <span class="size-1.5 shrink-0 rounded-full bg-accent" title={a.source === 'user' ? 'Yours' : 'Edited built-in'}></span>
                {/if}
                {#if a.def}<span class="shrink-0 text-xs text-faint">{SCOPE[a.def.scope]}</span>{/if}
              </button>
            {/each}
          </div>
        {/each}
      </nav>
      {#if hiddenCount}
        <label class="flex items-center gap-1.5 px-2 text-xs text-muted">
          <input type="checkbox" class="accent-accent" bind:checked={showHidden} /> Show {hiddenCount} hidden
        </label>
      {/if}

      <div class="mt-2 flex flex-col gap-1 border-t border-line pt-3">
        <div class="flex items-center gap-2 px-2">
          <span class="text-xs font-medium tracking-wide text-faint uppercase">Scripts</span>
          <button type="button" class="ml-auto text-xs text-accent hover:underline" onclick={() => openFolder(scriptsDir)}>folder</button>
        </div>
        {#each scriptList as s (s.name)}
          <div class="flex items-center gap-1 px-2 text-sm">
            <span class="mono min-w-0 flex-1 truncate text-muted" title={s.description ?? s.path}>{s.name}</span>
            <Button size="sm" variant="ghost" icon="play" aria-label="Run {s.name}" disabled={scriptRunner.running !== null} onclick={() => scriptRunner.run(s.name)} />
            <Button size="sm" variant="ghost" icon="plus" title="New action that runs this script" aria-label="New action from {s.name}" onclick={() => startNew({ label: s.name, description: s.description ?? '', scope: 'global', steps: [{ script: s.name }] })} />
          </div>
        {:else}
          <p class="px-2 text-xs text-faint">PowerShell files in the scripts folder show up here and can be used as action steps.</p>
        {/each}
      </div>

      <p class="px-2 text-xs text-faint">
        Actions are TOML files in
        <button type="button" class="mono text-muted hover:underline" onclick={() => openFolder(actionsDir)}>{actionsDir || 'actions'}</button>. Copy
        them to another PC, or use Copy TOML and Import.
      </p>
    </aside>

    <section class="min-w-0 rounded-panel border border-line bg-card/40 px-5 py-4">
      {#if selected === null}
        <EmptyState icon="bolt" title="Actions">
          <p>
            Named commands you run on a site, a service or Kiln itself: from a site's Tools, a service card, or the command
            palette. Chain steps; Kiln checks each one (exit code, output, files, URLs, ports) and stops when one fails.
          </p>
          <p class="mt-2">Pick one on the left to see how it works, or make your own.</p>
        </EmptyState>
      {:else if selected === 'new' || current}
        {#key editorKey}
          {#if current?.error}
            <div class="flex flex-col gap-3">
              <p class="text-danger">{current.id}.toml does not parse: {current.error}</p>
              <div class="flex gap-2">
                <Button onclick={() => current?.path && openFolder(current.path)}>Show the file</Button>
                <Button variant="ghost" onclick={async () => { if (current) { list = await api.deleteAction(current.id); selected = null; } }}>Delete it</Button>
              </div>
            </div>
          {:else}
            <ActionEditor
              info={current}
              {seed}
              scripts={scriptList}
              {groups}
              onsaved={(l, id) => {
                list = l;
                open(id);
              }}
              onremoved={(l) => {
                list = l;
                selected = l.some((a) => a.id === selected) ? selected : null;
                editorKey++;
              }}
              onduplicate={(def) => startNew(def)}
            />
          {/if}
        {/key}
      {:else}
        <p class="text-muted">That action is gone.</p>
      {/if}
    </section>
  </div>
{/if}

<Dialog open={importOpen} title="Import an action" onclose={() => (importOpen = false)} width="40rem">
  <div class="flex flex-col gap-2">
    <p class="text-sm text-muted">Paste an action's TOML (from Copy TOML, or a file someone shared). You can review it before saving.</p>
    <textarea class="mono h-72 rounded-ctl border border-line bg-surface p-3 text-xs" spellcheck="false" aria-label="TOML" bind:value={importText}></textarea>
    {#if importError}<p class="text-sm text-danger">{importError}</p>{/if}
  </div>
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (importOpen = false)}>Cancel</Button>
    <Button variant="primary" disabled={!importText.trim()} onclick={doImport}>Review</Button>
  {/snippet}
</Dialog>
