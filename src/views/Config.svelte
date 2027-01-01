<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage, isBusyError } from '../lib/api';
  import Button from '../lib/components/Button.svelte';
  import Dialog from '../lib/components/Dialog.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { nav } from '../lib/stores/nav.svelte';
  import { stack } from '../lib/stores/stack.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { ApacheModule, ConfigFile } from '../lib/types';

  let files = $state<ConfigFile[] | null>(null);
  let listError = $state<string | null>(null);
  let selected = $state<string | null>(null);
  let tab = $state<'edit' | 'modules'>('edit');

  let original = $state('');
  let text = $state('');
  let modified = $state(0);
  let loading = $state(false);
  let loadError = $state<string | null>(null);
  let saving = $state(false);
  /** The last check or save outcome, shown in the strip above the editor. */
  let outcome = $state<{ ok: boolean; title: string; detail: string | null } | null>(null);

  let modules = $state<ApacheModule[] | null>(null);
  let moduleFilter = $state('');
  let moduleBusy = $state<string | null>(null);

  let pendingSwitch = $state<string | null>(null);

  const file = $derived(files?.find((f) => f.id === selected) ?? null);
  const dirty = $derived(text !== original);
  const running = $derived(file ? services.statusOf(file.service)?.state === 'running' : false);
  const shownModules = $derived(
    (modules ?? []).filter((m) => m.name.includes(moduleFilter.trim().toLowerCase())),
  );

  onMount(() => {
    void loadList();
  });

  async function loadList() {
    try {
      files = await api.listConfigs();
      listError = null;
      if (!selected || !files.some((f) => f.id === selected)) {
        const first = files.find((f) => f.running && f.exists) ?? files.find((f) => f.exists) ?? files[0];
        if (first) await open(first.id);
      }
    } catch (e) {
      listError = errorMessage(e);
    }
  }

  async function open(id: string) {
    selected = id;
    outcome = null;
    loadError = null;
    loading = true;
    const f = files?.find((x) => x.id === id);
    if (!f?.modules) tab = 'edit';
    try {
      if (f && !f.exists) {
        original = text = '';
        return;
      }
      const t = await api.readConfig(id);
      if (selected !== id) return;
      original = text = t.text;
      modified = t.modified;
      if (tab === 'modules') await loadModules();
    } catch (e) {
      loadError = errorMessage(e);
      original = text = '';
    } finally {
      loading = false;
    }
  }

  function choose(id: string) {
    if (id === selected) return;
    if (dirty) pendingSwitch = id;
    else void open(id);
  }

  async function loadModules() {
    try {
      modules = (await api.apacheModules()).modules;
    } catch (e) {
      modules = null;
      toasts.push('error', `Read modules: ${errorMessage(e)}`);
    }
  }

  async function showTab(t: 'edit' | 'modules') {
    tab = t;
    if (t === 'modules' && modules === null) await loadModules();
  }

  function busyOrError(label: string, e: unknown) {
    if (isBusyError(e)) {
      toasts.push('info', `${label}: another operation is running`);
      return;
    }
    outcome = { ok: false, title: `${label} failed`, detail: errorMessage(e) };
  }

  async function save() {
    if (!file || !dirty || saving) return;
    saving = true;
    outcome = null;
    const willRestart = running;
    try {
      const r = await api.saveConfig(file.id, text, modified);
      original = text = r.text;
      modified = r.modified;
      outcome = {
        ok: true,
        title: r.restarted ? `Saved; ${file.serviceLabel} restarted` : willRestart ? 'Saved' : `Saved; ${file.serviceLabel} picks it up when it starts`,
        detail: r.checkOutput,
      };
      if (r.backup) toasts.push('success', `${file.label} saved. The old version is in ${r.backup}`);
      if (file.modules) modules = null;
    } catch (e) {
      busyOrError('Save', e);
    } finally {
      saving = false;
    }
  }

  async function toggleModule(m: ApacheModule, on: boolean) {
    if (!file) return;
    moduleBusy = m.name;
    outcome = null;
    try {
      const r = await api.setApacheModule(m.name, on);
      original = text = r.text;
      modified = r.modified;
      outcome = {
        ok: true,
        title: `${m.name} ${on ? 'on' : 'off'}${r.restarted ? `; ${file.serviceLabel} restarted` : ''}`,
        detail: r.checkOutput,
      };
      await loadModules();
    } catch (e) {
      busyOrError(`${on ? 'Turn on' : 'Turn off'} ${m.name}`, e);
      await loadModules(); // the checkbox shows the file again
    } finally {
      moduleBusy = null;
    }
  }

  function discard() {
    text = original;
    outcome = null;
  }

  function onKey(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's' && tab === 'edit') {
      e.preventDefault();
      void save();
    }
  }

  async function reveal() {
    if (!file) return;
    try {
      await api.openPath(file.path);
    } catch (e) {
      toasts.push('error', errorMessage(e));
    }
  }
</script>

<svelte:window onkeydown={onKey} />

{#if files === null && listError}
  <EmptyState icon="file" title="Could not list the config files">
    <p>{listError}</p>
    <div class="mt-3"><Button onclick={loadList}>Try again</Button></div>
  </EmptyState>
{:else if files === null}
  <p class="text-muted" role="status">Finding config files...</p>
{:else if files.length === 0}
  <EmptyState icon="file" title="No config files yet">
    Install Apache, Nginx, a database or PHP on the Setup page and their config files show up here.
  </EmptyState>
{:else}
  <div class="grid h-full min-h-0 grid-cols-[15rem_1fr] gap-4">
    <nav aria-label="Config files" class="flex min-h-0 flex-col gap-1 overflow-y-auto">
      {#each files as f (f.id)}
        {const up = $derived(services.statusOf(f.service)?.state === 'running')}
        <button
          type="button"
          class="flex flex-col items-start rounded-ctl px-3 py-2 text-left transition-colors duration-150 {f.id === selected
            ? 'bg-card-hi text-fg'
            : 'text-muted hover:bg-card hover:text-fg'}"
          aria-current={f.id === selected ? 'true' : undefined}
          onclick={() => choose(f.id)}
        >
          <span class="mono truncate text-sm {f.exists ? '' : 'line-through opacity-60'}">{f.label}</span>
          <span class="flex items-center gap-1.5 text-xs text-faint">
            <span class="size-1.5 rounded-full {up ? 'bg-ok' : 'bg-faint/50'}"></span>
            {f.serviceLabel}{up ? ', running' : ''}
          </span>
        </button>
      {/each}
    </nav>

    {#if file}
      <section class="flex min-h-0 flex-col gap-3" aria-label={file.label}>
        <header class="flex flex-wrap items-center gap-3">
          <div class="min-w-0 flex-1">
            <h2 class="mono text-lg">{file.label}</h2>
            <p class="mono truncate text-xs text-faint select-text" title={file.path}>{file.path}</p>
          </div>
          {#if file.modules}
            <div class="flex rounded-ctl border border-line p-0.5" role="tablist" aria-label="View">
              {#each [{ id: 'edit', label: 'Edit' }, { id: 'modules', label: 'Modules' }] as t (t.id)}
                <button
                  type="button"
                  role="tab"
                  aria-selected={tab === t.id}
                  class="h-control-sm rounded-[5px] px-3 text-sm transition-colors {tab === t.id ? 'bg-card-hi text-fg' : 'text-muted hover:text-fg'}"
                  onclick={() => showTab(t.id as 'edit' | 'modules')}
                >
                  {t.label}
                </button>
              {/each}
            </div>
          {/if}
          <Button size="sm" variant="ghost" icon="history" disabled={dirty} title={dirty ? 'Save or discard your edits first' : undefined} onclick={() => nav.showHistory(file.path)}>History</Button>
          <Button size="sm" variant="ghost" icon="folder" disabled={!file.exists} onclick={reveal}>Show in folder</Button>
        </header>

        <div
          class="flex items-start gap-3 rounded-panel border px-3 py-2 text-sm {outcome === null
            ? 'border-line bg-sidebar text-muted'
            : outcome.ok
              ? 'border-ok/40 bg-ok-dim text-ok'
              : 'border-danger/50 bg-danger-dim text-danger'}"
          role={outcome && !outcome.ok ? 'alert' : 'status'}
          aria-live="polite"
        >
          <Icon name={outcome === null ? 'check' : outcome.ok ? 'check' : 'alert'} size={16} />
          <div class="min-w-0 flex-1">
            {#if outcome === null}
              <p>
                {#if file.check}
                  Saving runs <span class="mono text-fg">{file.check}</span> first{running
                    ? `, then restarts ${file.serviceLabel}`
                    : ''}. If either fails, the old file goes back.
                {:else if running}
                  Saving restarts {file.serviceLabel}. If it does not come back up, the old file goes back and it starts again.
                {:else}
                  {file.serviceLabel} has no syntax check, and it is not running: the file is checked when it next starts.
                {/if}
                A backup is kept either way.
              </p>
            {:else}
              <p class="font-medium">{outcome.title}</p>
              {#if outcome.detail}
                <pre class="mono mt-1 max-h-40 overflow-auto text-xs whitespace-pre-wrap opacity-90 select-text">{outcome.detail}</pre>
              {/if}
            {/if}
          </div>
          {#if outcome}
            <button type="button" class="opacity-70 hover:opacity-100" aria-label="Dismiss" onclick={() => (outcome = null)}>
              <Icon name="x" size={14} />
            </button>
          {/if}
        </div>

        {#if !file.exists}
          <EmptyState icon="file" title="This file does not exist">
            {file.serviceLabel} would read it from <span class="mono break-all">{file.path}</span>.
          </EmptyState>
        {:else if loadError}
          <p class="text-danger" role="alert">{loadError}</p>
        {:else if tab === 'edit'}
          <label class="sr-only" for="config-text">{file.label}</label>
          <textarea
            id="config-text"
            class="mono min-h-0 flex-1 resize-none rounded-panel border border-line bg-card p-3 text-sm leading-relaxed text-fg focus:border-faint"
            spellcheck="false"
            wrap="off"
            disabled={loading || saving}
            bind:value={text}
          ></textarea>
          <footer class="flex items-center gap-2">
            <span class="text-sm text-faint">{dirty ? 'Unsaved changes' : loading ? 'Reading...' : 'Ctrl+S saves'}</span>
            <span class="flex-1"></span>
            <Button variant="ghost" disabled={!dirty || saving} onclick={discard}>Discard changes</Button>
            <Button variant="primary" icon={running ? 'restart' : 'check'} disabled={!dirty || saving || stack.busy} onclick={save}>
              {saving ? (file.check ? `Running ${file.check}...` : 'Saving...') : running ? `Save and restart ${file.serviceLabel}` : 'Save'}
            </Button>
          </footer>
        {:else}
          <div class="flex items-center gap-3">
            <span class="text-sm text-muted">
              {modules ? `${modules.filter((m) => m.enabled).length} of ${modules.length} modules on` : 'Reading modules...'}
            </span>
            <label class="sr-only" for="module-filter">Filter modules</label>
            <input
              id="module-filter"
              class="h-control-sm w-44 rounded-ctl border border-line bg-card px-2 text-sm text-fg placeholder:text-faint"
              placeholder="Filter"
              bind:value={moduleFilter}
            />
            {#if dirty}
              <span class="text-sm text-warn">Save or discard your edits first</span>
            {/if}
          </div>
          <ul class="grid min-h-0 grid-cols-[repeat(auto-fill,minmax(13rem,1fr))] content-start gap-1.5 overflow-y-auto" aria-label="Modules">
            {#each shownModules as m (m.name)}
              <li>
                <label
                  class="flex h-8 cursor-pointer items-center gap-2 rounded-ctl border px-2 text-sm transition-colors {m.enabled
                    ? 'border-ok/40 bg-ok-dim text-ok'
                    : 'border-line bg-card text-muted hover:text-fg'} {moduleBusy === m.name ? 'opacity-60' : ''}"
                  title={m.exists === false ? `${m.file} is missing` : m.file}
                >
                  <input
                    type="checkbox"
                    class="accent-[var(--color-ok)]"
                    checked={m.enabled}
                    disabled={moduleBusy !== null || dirty || stack.busy || (m.exists === false && !m.enabled)}
                    onchange={(ev) => toggleModule(m, ev.currentTarget.checked)}
                  />
                  <span class="mono truncate {m.exists === false ? 'text-danger line-through' : ''}">{m.name.replace(/_module$/, '')}</span>
                </label>
              </li>
            {/each}
          </ul>
        {/if}
      </section>
    {/if}
  </div>
{/if}

<Dialog open={pendingSwitch !== null} title="Discard your changes?" onclose={() => (pendingSwitch = null)}>
  <p>{file?.label} has edits that are not saved yet.</p>
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (pendingSwitch = null)}>Keep editing</Button>
    <Button
      variant="danger"
      onclick={() => {
        const id = pendingSwitch;
        pendingSwitch = null;
        if (id) void open(id);
      }}
    >
      Discard changes
    </Button>
  {/snippet}
</Dialog>
