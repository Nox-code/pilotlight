<script lang="ts">
  import { SECTION_LABEL as label } from '../lib/ui';
  import { onMount } from 'svelte';
  import { RECIPES } from '../lib/actionsMeta';
  import { api, errorMessage } from '../lib/api';
  import ActionEditor from '../lib/components/actions/ActionEditor.svelte';
  import ActionOverview from '../lib/components/actions/ActionOverview.svelte';
  import Button from '../lib/components/Button.svelte';
  import Dialog from '../lib/components/Dialog.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import { actions } from '../lib/stores/actions.svelte';
  import { scripts as scriptRunner } from '../lib/stores/scripts.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { ActionDef, ActionInfo, ActionScope, ScriptInfo } from '../lib/types';

  let list = $state<ActionInfo[] | null>(null);
  let loadError = $state<string | null>(null);
  let scriptList = $state<ScriptInfo[]>([]);
  let actionsDir = $state('');
  let scriptsDir = $state('');
  let filter = $state('');
  let scopeFilter = $state<ActionScope | 'all'>('all');
  let listTab = $state<'actions' | 'scripts'>('actions');
  let showHidden = $state(false);

  /** An existing action by id, or 'new'; `editing` opens the builder instead of its page. */
  let selected = $state<string | null>(null);
  let editing = $state(false);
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
  const visible = $derived((list ?? []).filter((a) => !a.hidden || showHidden));
  const scopeCount = (s: ActionScope | 'all') => visible.filter((a) => s === 'all' || a.def?.scope === s).length;
  const shown = $derived(
    visible.filter((a) => {
      if (scopeFilter !== 'all' && a.def?.scope !== scopeFilter) return false;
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
    editing = false;
    seed = null;
    editorKey++;
  }
  function startNew(def: ActionDef | null = null) {
    selected = 'new';
    editing = true;
    seed = def;
    editorKey++;
  }
  function edit() {
    editing = true;
    editorKey++;
  }
  function leaveEditor() {
    if (selected === 'new') selected = null;
    editing = false;
    editorKey++;
  }

  /** The builder gets the full width; the list comes back when you leave it. */
  const inEditor = $derived(selected === 'new' || (editing && !!current && !current.error));

  const SCOPE: Record<ActionScope, string> = { global: 'Pilotlight', site: 'Site', service: 'Service' };
  const SCOPE_FILTERS: [ActionScope | 'all', string][] = [
    ['all', 'All'],
    ['site', 'Site'],
    ['service', 'Service'],
    ['global', 'Pilotlight'],
  ];

  /** The row's Run button: runs straight away when there is only one place to run it, else opens its page. */
  async function quickRun(a: ActionInfo) {
    const def = a.def;
    if (!def) return;
    const target = def.scope === 'global' ? {} : def.scope === 'service' && def.service ? { service: def.service } : null;
    if (!target) {
      open(a.id);
      return;
    }
    try {
      const offer = (await api.actionOffers(target)).find((o) => o.id === a.id);
      const where = def.service ? (services.list.find((s) => s.name === def.service)?.label ?? def.service) : '';
      if (!offer) toasts.push('info', `${def.label} is not offered (hidden, or it has problems)`);
      else actions.request(offer, target, where);
    } catch (e) {
      toasts.push('error', errorMessage(e));
    }
  }

  function useRecipe(r: (typeof RECIPES)[number]) {
    const def = r.def();
    if (def.steps[0]?.script !== undefined && scriptList[0]) def.steps[0].script = scriptList[0].name;
    startNew(def);
  }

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
  <div class="mx-auto flex max-w-6xl flex-col gap-5">
    <div class="flex flex-wrap items-center gap-3">
      <p class="min-w-0 flex-1 text-pretty text-muted">Named commands with built-in checks. Run them from a site's Tools, a service card or the command palette.</p>
      <Button onclick={() => (importOpen = true)}>Import TOML</Button>
      <Button variant="primary" icon="plus" onclick={() => startNew()}>New action</Button>
    </div>

    <div class="grid items-start gap-5 {inEditor ? 'grid-cols-1' : 'grid-cols-[18.5rem_1fr]'}">
      <aside class="flex min-w-0 flex-col gap-2.5" hidden={inEditor}>
        <div class="flex gap-1 border-b border-line" role="tablist" aria-label="Show">
          <button
            type="button"
            role="tab"
            aria-selected={listTab === 'actions'}
            class="-mb-px border-b-2 px-2.5 py-1.5 {listTab === 'actions' ? 'border-accent font-semibold text-fg' : 'border-transparent text-muted hover:text-fg'}"
            onclick={() => (listTab = 'actions')}
          >
            Actions <span class="font-normal text-muted">{visible.length}</span>
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={listTab === 'scripts'}
            class="-mb-px border-b-2 px-2.5 py-1.5 {listTab === 'scripts' ? 'border-accent font-semibold text-fg' : 'border-transparent text-muted hover:text-fg'}"
            onclick={() => (listTab = 'scripts')}
          >
            Scripts <span class="font-normal text-muted">{scriptList.length}</span>
          </button>
        </div>

        {#if listTab === 'actions'}
          <label class="relative block">
            <span class="sr-only">Filter actions</span>
            <Icon name="search" size={14} class="absolute top-2.5 left-2.5 text-muted" />
            <input class="h-8.5 w-full rounded-ctl border border-line bg-card pr-2.5 pl-8 text-sm placeholder:text-muted" placeholder="Filter by name or group" bind:value={filter} />
          </label>
          <div class="flex flex-wrap gap-1.5" role="radiogroup" aria-label="Runs on">
            {#each SCOPE_FILTERS as [s, l] (s)}
              {const n = $derived(scopeCount(s))}
              {#if s === 'all' || n}
                <button
                  type="button"
                  role="radio"
                  aria-checked={scopeFilter === s}
                  class="h-control-sm rounded-full border px-2.5 text-sm transition-colors {scopeFilter === s ? 'border-accent bg-accent-dim text-accent' : 'border-line text-fg/80 hover:text-fg'}"
                  onclick={() => (scopeFilter = s)}>{l} {n}</button
                >
              {/if}
            {/each}
          </div>

          <nav class="mt-1 flex flex-col gap-3" aria-label="Action list">
            {#each grouped as [group, items] (group)}
              <div class="flex flex-col gap-px">
                <span class="px-2 pb-0.5 {label}">{group}</span>
                {#each items as a (a.id)}
                  {const isCurrent = $derived(selected === a.id)}
                  <div class="group flex items-center rounded-ctl transition-colors {isCurrent ? 'bg-card-hi shadow-[inset_2px_0_0_var(--color-accent)]' : 'hover:bg-card'} {a.hidden ? 'opacity-60' : ''}">
                    <button
                      type="button"
                      class="flex min-w-0 flex-1 items-center gap-2 px-2 py-1.5 text-left text-sm {isCurrent ? 'font-semibold text-fg' : 'text-fg/80 group-hover:text-fg'}"
                      aria-current={isCurrent ? 'true' : undefined}
                      onclick={() => open(a.id)}
                    >
                      <span class="min-w-0 flex-1 truncate">{a.def?.label ?? `${a.id}.toml`}</span>
                      {#if a.error || a.problems.length}
                        <span class="text-danger" title={a.error ?? a.problems.join('\n')}><Icon name="alert" size={13} /></span>
                      {/if}
                      {#if a.def?.pinned}<span class="text-accent" title="Pinned to the top of Tools"><Icon name="star" size={12} /></span>{/if}
                      {#if a.source !== 'builtin'}<span class="text-xs font-normal text-accent">{a.source === 'user' ? 'yours' : 'edited'}</span>{/if}
                      {#if a.def}<span class="text-xs font-normal text-muted">{SCOPE[a.def.scope]}</span>{/if}
                    </button>
                    {#if a.def && !a.error && !a.hidden}
                      <button
                        type="button"
                        class="mr-1 flex size-7 shrink-0 items-center justify-center rounded-ctl bg-accent-dim text-accent opacity-0 transition-opacity group-hover:opacity-100 focus-visible:opacity-100"
                        aria-label="Run {a.def.label}"
                        title={a.def.scope === 'global' || (a.def.scope === 'service' && a.def.service) ? 'Run' : 'Pick where to run it'}
                        onclick={() => quickRun(a)}
                      >
                        <Icon name="play" size={12} />
                      </button>
                    {/if}
                  </div>
                {/each}
              </div>
            {:else}
              <p class="px-2 text-sm text-muted">No actions match.</p>
            {/each}
          </nav>
          {#if hiddenCount}
            <label class="flex items-center gap-1.5 px-2 text-sm text-muted">
              <input type="checkbox" class="accent-accent" bind:checked={showHidden} /> Show {hiddenCount} hidden
            </label>
          {/if}
        {:else}
          <div class="flex flex-col gap-1">
            {#each scriptList as s (s.name)}
              <div class="group flex items-center gap-1 rounded-ctl px-2 py-1 hover:bg-card">
                <span class="min-w-0 flex-1">
                  <span class="mono block truncate text-sm">{s.name}.ps1</span>
                  {#if s.description}<span class="block truncate text-xs text-muted">{s.description}</span>{/if}
                </span>
                <Button size="sm" variant="ghost" icon="play" aria-label="Run {s.name}" disabled={scriptRunner.running !== null} onclick={() => scriptRunner.run(s.name)} />
                <Button
                  size="sm"
                  variant="ghost"
                  icon="plus"
                  title="New action that runs this script"
                  aria-label="New action from {s.name}"
                  onclick={() => startNew({ label: s.name, description: s.description ?? '', scope: 'global', steps: [{ script: s.name }] })}
                />
              </div>
            {:else}
              <p class="px-2 text-sm text-pretty text-muted">PowerShell files in the scripts folder show up here. Run them, or use them as action steps.</p>
            {/each}
            <button type="button" class="mt-1 self-start px-2 text-sm text-accent hover:underline" onclick={() => openFolder(scriptsDir)}>Open the scripts folder</button>
          </div>
        {/if}
      </aside>

      <section class="min-w-0 rounded-panel border border-line bg-card/40 px-5 py-4">
        {#if selected === null}
          <div class="flex flex-col gap-4">
            <div class="flex flex-col gap-3.5 rounded-panel border border-line bg-sidebar p-5">
              <div>
                <h2 class="text-lg">Start from a recipe</h2>
                <p class="text-muted">Each one opens the builder already filled in. Change anything before you save.</p>
              </div>
              <div class="grid grid-cols-[repeat(auto-fit,minmax(15rem,1fr))] gap-2.5">
                {#each RECIPES as r (r.title)}
                  <button type="button" class="flex min-h-22 items-start gap-3 rounded-panel border border-line bg-card p-3.5 text-left transition-colors hover:border-faint" onclick={() => useRecipe(r)}>
                    <span class="mono flex size-8.5 shrink-0 items-center justify-center rounded-lg bg-card-hi text-sm text-accent">{r.glyph}</span>
                    <span class="flex min-w-0 flex-col gap-0.5">
                      <span class="font-semibold">{r.title}</span>
                      <span class="text-sm text-pretty text-muted">{r.blurb}</span>
                      <span class="mono mt-1 truncate text-xs text-fg/80">{r.sample}</span>
                    </span>
                  </button>
                {/each}
              </div>
            </div>

            <div class="grid grid-cols-[repeat(auto-fit,minmax(12rem,1fr))] gap-2.5">
              <div class="rounded-panel border border-line bg-sidebar px-4 py-3.5">
                <span class={label}>On a site</span>
                <p class="mt-1 text-pretty">The Sites page, <span class="font-semibold">Tools</span> on the site's row. Pinned ones come first.</p>
              </div>
              <div class="rounded-panel border border-line bg-sidebar px-4 py-3.5">
                <span class={label}>On a service</span>
                <p class="mt-1 text-pretty">Buttons on the service's card on the Dashboard.</p>
              </div>
              <div class="rounded-panel border border-line bg-sidebar px-4 py-3.5">
                <span class={label}>Anywhere</span>
                <p class="mt-1 text-pretty">Press <kbd class="mono rounded border border-line bg-card-hi px-1.5 text-xs">Ctrl K</kbd> and type its name.</p>
              </div>
            </div>

            <div class="flex flex-col gap-1.5 rounded-panel border border-line bg-sidebar px-4 py-3.5">
              <span class={label}>How a run works</span>
              <ol class="flex flex-wrap items-center gap-x-5 gap-y-2">
                {#each ['Steps run in order', 'Pilotlight checks each one: exit code, output, files, a URL or a port', 'The first failure stops the run'] as t, i (t)}
                  <li class="flex items-center gap-2">
                    <span class="mono flex size-5.5 items-center justify-center rounded-full bg-card-hi text-xs text-muted">{i + 1}</span>{t}
                  </li>
                {/each}
              </ol>
            </div>

            <p class="text-sm text-muted">
              Actions are TOML files in <span class="mono text-fg/80">{actionsDir || 'the actions folder'}</span> ·
              <button type="button" class="text-accent hover:underline" onclick={() => openFolder(actionsDir)}>Open the folder</button>
            </p>
          </div>
        {:else if selected === 'new' || current}
          {#key editorKey}
            {#if current?.error}
              <div class="flex flex-col gap-3">
                <p class="text-danger">{current.id}.toml does not parse: {current.error}</p>
                <div class="flex gap-2">
                  <Button onclick={() => current?.path && openFolder(current.path)}>Show the file</Button>
                  <Button
                    variant="ghost"
                    onclick={async () => {
                      if (current) {
                        list = await api.deleteAction(current.id);
                        selected = null;
                      }
                    }}>Delete it</Button
                  >
                </div>
              </div>
            {:else if editing || selected === 'new'}
              <ActionEditor
                info={current}
                {seed}
                scripts={scriptList}
                {groups}
                onsaved={(l, id) => {
                  list = l;
                  open(id);
                }}
                ondone={leaveEditor}
                onremoved={(l) => {
                  list = l;
                  selected = l.some((a) => a.id === selected) ? selected : null;
                  editing = false;
                  editorKey++;
                }}
                onduplicate={(def) => startNew(def)}
              />
            {:else if current?.def}
              <ActionOverview
                info={{ ...current, def: current.def }}
                onedit={edit}
                onduplicate={(def) => startNew(def)}
                onremoved={(l) => {
                  list = l;
                  selected = l.some((a) => a.id === selected) ? selected : null;
                  editorKey++;
                }}
              />
            {/if}
          {/key}
        {:else}
          <p class="text-muted">That action is gone.</p>
        {/if}
      </section>
    </div>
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
