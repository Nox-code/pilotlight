<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage, on } from '../lib/api';
  import Button from '../lib/components/Button.svelte';
  import Dialog from '../lib/components/Dialog.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import { bytes, relTime } from '../lib/format';
  import { nav } from '../lib/stores/nav.svelte';
  import { php } from '../lib/stores/php.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { AvailableVersion, CacertStatus, InstallProgress, InstallReport, NodeSource, SetupState, Tool, ToolStatus, ToolUpdate } from '../lib/types';

  let st = $state<SetupState | null>(null);
  let loadError = $state<string | null>(null);
  let rootInput = $state('');
  let creating = $state(false);

  /** The tool being installed right now, and its live progress. */
  let installing = $state<Tool | null>(null);
  let progress = $state<InstallProgress | null>(null);
  let lastLine = $state('');
  /** Result of the last install per tool, shown under its row until dismissed. */
  let results = $state<Partial<Record<Tool, { report: InstallReport | null; error: string | null }>>>({});
  /** The row whose version list is open. */
  let picking = $state<Tool | null>(null);
  let available = $state<Partial<Record<Tool, AvailableVersion[]>>>({});
  let availableError = $state<string | null>(null);
  let chosen = $state<Partial<Record<Tool, string>>>({});
  let queue = $state<Tool[]>([]);
  let busyRow = $state<Tool | null>(null);
  /** Newer releases of what is installed (fetched after the page shows; none when offline). */
  let updates = $state<ToolUpdate[]>([]);
  let cacert = $state<CacertStatus | null>(null);
  let checkingCacert = $state(false);
  /** The row whose installed versions are listed with Delete buttons. */
  let managing = $state<Tool | null>(null);
  /** The version waiting for the delete confirmation. */
  let deleting = $state<{ tool: Tool; label: string; folder: string } | null>(null);
  let deleteBusy = $state(false);
  let deleteError = $state<string | null>(null);

  const STACK: Tool[] = ['php', 'apache', 'nginx', 'mysql', 'postgresql', 'mailpit', 'redis', 'memcached', 'composer', 'node', 'cloudflared'];
  const SYSTEM: Tool[] = ['vcredist', 'git', 'nvm'];
  const DB_TOOLS: Tool[] = ['heidisql', 'adminer', 'dbeaver'];
  /** Rows that also take a zip you downloaded yourself. */
  const FROM_ZIP: Tool[] = ['php', 'apache', 'nginx', 'mysql', 'node'];
  /** One copy only (no version folders): nothing to add once installed. */
  const SINGLE: Tool[] = ['mailpit', 'composer', 'cloudflared', 'heidisql', 'adminer'];

  const byTool = $derived(new Map((st?.tools ?? []).map((t) => [t.tool, t])));
  const required = $derived((st?.tools ?? []).filter((t) => t.health !== 'optional' && !(t.tool === 'nvm' || t.tool === 'git')));
  const readyCount = $derived(required.filter((t) => t.health === 'ok' || t.health === 'warn').length);
  /** What "Install missing" would do, in order: the runtime first, then the stack. */
  const missing = $derived(
    (st?.tools ?? []).filter(
      (t) =>
        (t.tool === 'vcredist' && t.health !== 'ok' && t.install === 'winget') ||
        (STACK.includes(t.tool) && t.health === 'missing' && t.install === 'download'),
    ),
  );

  async function refresh() {
    try {
      st = await api.setupState();
      loadError = null;
      if (!rootInput) rootInput = st.root || st.suggestedRoot;
    } catch (e) {
      loadError = errorMessage(e);
    }
  }

  async function loadUpdates(refreshList = false) {
    try {
      updates = await api.checkUpdates(refreshList);
    } catch {
      // the badges are a hint: no list, no badges
    }
  }

  async function loadCacert() {
    cacert = await api.checkCacert(false).catch(() => null);
  }

  async function checkCacertNow() {
    checkingCacert = true;
    try {
      cacert = await api.checkCacert(true);
      toasts.push(cacert.backup ? 'success' : 'info', cacert.backup ? `${cacert.message} The old one is backed up at ${cacert.backup}.` : (cacert.message ?? 'Checked.'));
    } catch (e) {
      toasts.push('error', `CA bundle: ${errorMessage(e)}`);
    } finally {
      checkingCacert = false;
    }
  }

  /** The MySQL row also shows MariaDB releases (they share bin\mysql). */
  const updatesFor = (t: Tool) => updates.filter((u) => u.tool === t || (t === 'mysql' && u.tool === 'mariadb'));

  async function applyUpdate(t: ToolStatus, u: ToolUpdate) {
    picking = null;
    const ok = await run(t.tool, () => (u.inPlace ? api.updateTool(t.tool) : api.installTool(t.tool, u.version)));
    if (ok) toasts.push('success', u.inPlace ? `Updated ${t.label} to ${u.version}.` : `Installed ${u.label} next to ${u.current}.`);
  }

  onMount(() => {
    void refresh().then(() => loadUpdates());
    void loadCacert();
    const un = on.installProgress((p) => {
      progress = p;
      if (p.line) lastLine = p.line;
    });
    return () => void un.then((f) => f());
  });

  async function createRoot() {
    creating = true;
    try {
      await api.createRoot(rootInput);
      toasts.push('success', `Created the stack folder ${rootInput}.`);
      await refresh();
      void services.refresh();
    } catch (e) {
      toasts.push('error', `Create folder: ${errorMessage(e)}`);
    } finally {
      creating = false;
    }
  }

  async function openPicker(tool: Tool, refreshList = false) {
    if (picking === tool && !refreshList) {
      picking = null;
      return;
    }
    picking = tool;
    availableError = null;
    if (available[tool] && !refreshList) return;
    try {
      const list = await api.listAvailable(tool, refreshList);
      available[tool] = list;
      const pick = list.find((v) => v.recommended && !v.installed) ?? list.find((v) => !v.installed);
      if (pick) chosen[tool] = pick.version;
    } catch (e) {
      availableError = errorMessage(e);
    }
  }

  /** Runs one install; returns false when it failed or was cancelled. */
  async function run(tool: Tool, go: () => Promise<InstallReport>): Promise<boolean> {
    installing = tool;
    progress = null;
    lastLine = 'Starting';
    delete results[tool];
    try {
      const report = await go();
      results[tool] = { report, error: null };
      return true;
    } catch (e) {
      results[tool] = { report: null, error: errorMessage(e) };
      return false;
    } finally {
      installing = null;
      progress = null;
      available = {};
      await refresh();
      void loadUpdates();
      void services.refresh();
      void php.refresh();
    }
  }

  async function install(tool: Tool, version: string | null) {
    picking = null;
    const ok = await run(tool, () => api.installTool(tool, version));
    const label = byTool.get(tool)?.label ?? tool;
    if (ok) toasts.push('success', `Installed ${label}.`);
  }

  async function installZip(tool: Tool) {
    const label = byTool.get(tool)?.label ?? tool;
    const path = await api.pickZip(`Choose a ${label} zip`).catch(() => null);
    if (!path) return;
    picking = null;
    if (await run(tool, () => api.installFromZip(tool, path))) toasts.push('success', `Installed ${label} from the zip.`);
  }

  async function installMissing() {
    queue = missing.map((t) => t.tool);
    while (queue.length) {
      const tool = queue[0];
      if (!tool) break;
      const ok = await run(tool, () => api.installTool(tool, null));
      queue = ok ? queue.slice(1) : [];
    }
  }

  function cancel() {
    queue = [];
    void api.cancelInstall();
  }

  async function addToPath(tool: Tool) {
    busyRow = tool;
    try {
      st = await api.addToolToPath(tool);
      toasts.push('success', 'Added to your PATH. New terminals will find it.');
    } catch (e) {
      toasts.push('error', `Add to PATH: ${errorMessage(e)}`);
    } finally {
      busyRow = null;
    }
  }

  async function setNodeSource(source: NodeSource) {
    try {
      const c = await api.getConfig();
      await api.setPrefs({ ...c.prefs, nodeSource: source });
      await refresh();
    } catch (e) {
      toasts.push('error', `Node: ${errorMessage(e)}`);
    }
  }

  async function turnOn(name: string, label: string) {
    try {
      await api.enableService(name);
      await services.refresh();
      toasts.push('success', `The ${label} service is on: it shows on the Dashboard and starts with Start all`);
    } catch (e) {
      toasts.push('error', `${label}: ${errorMessage(e)}`);
    }
  }

  /** The version the stack uses: the selected one, else the newest (what services fall back to). */
  const inUse = (t: ToolStatus) => (t.selected && t.installed.includes(t.selected) ? t.selected : (t.installed[0] ?? null));

  async function confirmDelete() {
    if (!deleting) return;
    const d = deleting;
    deleteBusy = true;
    deleteError = null;
    try {
      st = await api.deleteToolVersion(d.tool, d.folder);
      toasts.push('success', `Moved ${d.label} ${d.folder} to the Recycle Bin.`);
      deleting = null;
      if (!st.tools.find((t) => t.tool === d.tool)?.removable.length) managing = null;
      void services.refresh();
      if (d.tool === 'php') void php.refresh();
    } catch (e) {
      deleteError = errorMessage(e);
    } finally {
      deleteBusy = false;
    }
  }

  async function setNodeVersion(folder: string) {
    try {
      const r = await api.setNodeVersion(folder);
      st = r.setup;
      if (r.path) toasts.push('info', `Node: ${r.path}. Open a new terminal to use it.`);
    } catch (e) {
      toasts.push('error', `Node version: ${errorMessage(e)}`);
    }
  }

  const dot: Record<ToolStatus['health'], string> = {
    ok: 'bg-ok',
    warn: 'bg-accent',
    missing: 'bg-danger',
    optional: 'bg-faint',
  };
  const healthText: Record<ToolStatus['health'], string> = {
    ok: 'Ready',
    warn: 'Needs attention',
    missing: 'Missing',
    optional: 'Not installed (optional)',
  };
  const sourceText: Record<string, string> = { nvm: 'nvm', pilotlight: 'Pilotlight', path: 'PATH', system: 'Windows' };
  const nodeSources: { id: NodeSource; label: string; title: string }[] = [
    { id: 'auto', label: 'Auto', title: 'Use Node from PATH or nvm when there is one, otherwise Pilotlight’s own' },
    { id: 'system', label: 'PATH / nvm', title: 'Always use the Node a new terminal finds' },
    { id: 'pilotlight', label: 'Pilotlight’s own', title: 'Always use a Node installed by Pilotlight in bin\\nodejs' },
  ];

  function pct(p: InstallProgress | null): number | null {
    if (!p || p.phase !== 'download' || !p.total) return null;
    return Math.min(100, Math.round((p.done / p.total) * 100));
  }
  const installVerb = (t: ToolStatus) => (t.health === 'warn' && t.tool === 'vcredist' ? 'Update' : 'Install');
</script>

{#snippet row(t: ToolStatus)}
  {@const isInstalling = installing === t.tool}
  {@const result = results[t.tool]}
  {@const p = pct(progress)}
  <li class="relative">
    <div class="flex items-start gap-4 px-4 py-3.5">
      <span class="mt-2 size-2.5 shrink-0 rounded-full {isInstalling ? 'bg-accent animate-breathe' : dot[t.health]}" role="img" aria-label={healthText[t.health]}></span>
      <div class="min-w-0 flex-1">
        <p class="flex flex-wrap items-baseline gap-x-2">
          <span class="text-base font-semibold">{t.label}</span>
          <span class="text-sm text-muted">{t.purpose}</span>
        </p>
        {#if t.installed.length}
          <p class="mt-0.5 flex min-w-0 items-baseline gap-2 text-xs text-faint">
            <span class="mono truncate" title={t.installed.join(', ')}
              >{t.installed.length > 1 ? `${t.installed.length} versions: ` : ''}{t.installed.join(', ')}</span
            >
            {#if t.removable.length}
              <button
                type="button"
                class="shrink-0 text-accent underline-offset-2 hover:underline"
                aria-expanded={managing === t.tool}
                aria-controls="versions-{t.tool}"
                onclick={() => (managing = managing === t.tool ? null : t.tool)}>{managing === t.tool ? 'Done' : 'Manage versions'}</button
              >
            {/if}
          </p>
        {/if}
        {#if managing === t.tool}
          {@const keep = inUse(t)}
          <ul id="versions-{t.tool}" class="mt-2 flex flex-col divide-y divide-line rounded-ctl border border-line bg-surface/40" aria-label="{t.label} versions">
            {#each t.installed as f (f)}
              <li class="flex items-center gap-3 px-3 py-1.5 text-sm">
                <span class="mono min-w-0 flex-1 truncate">{f}</span>
                {#if f === keep}
                  <span class="rounded-full bg-accent-dim px-2 py-0.5 text-xs text-accent">In use</span>
                {:else if t.removable.includes(f)}
                  <Button
                    variant="ghost"
                    size="sm"
                    icon="trash"
                    disabled={installing !== null || deleteBusy}
                    aria-label="Delete {t.label} {f}"
                    onclick={() => {
                      deleteError = null;
                      deleting = { tool: t.tool, label: t.label, folder: f };
                    }}>Delete</Button
                  >
                {/if}
              </li>
            {/each}
          </ul>
        {/if}
        {#each updatesFor(t.tool) as u (u.tool + u.version)}
          <p class="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-sm">
            <span class="rounded-full bg-accent-dim px-2 py-0.5 text-xs text-accent">{u.version} available</span>
            <span class="text-muted">
              {u.inPlace ? `You have ${u.current}. Updating keeps a backup of it.` : `You have ${u.current}. Installs next to it; switch when you are ready.`}
            </span>
            <button
              type="button"
              class="text-accent underline-offset-2 hover:underline disabled:text-faint disabled:no-underline"
              disabled={installing !== null}
              onclick={() => applyUpdate(t, u)}>{u.inPlace ? `Update to ${u.version}` : `Install ${u.version}`}</button
            >
          </p>
        {/each}
        {#if t.onPath}
          <p class="mt-0.5 flex min-w-0 items-center gap-1.5 text-xs text-muted">
            <span class="shrink-0 rounded-full bg-card-hi px-1.5 py-px text-faint">{sourceText[t.onPath.source] ?? t.onPath.source}</span>
            {#if t.onPath.version}<span class="shrink-0">{t.onPath.version}</span>{/if}
            {#if t.onPath.path}<span class="mono truncate text-faint" title={t.onPath.path}>{t.onPath.path}</span>{/if}
          </p>
        {/if}
        {#if t.note}
          <p class="mt-1 text-sm {t.health === 'missing' || t.health === 'warn' ? 'text-fg' : 'text-muted'}">{t.note}</p>
        {/if}
        {#if t.tool === 'node' && st}
          <div class="mt-2 flex flex-wrap items-center gap-3">
            <div class="inline-flex rounded-ctl border border-line p-0.5" role="radiogroup" aria-label="Which Node Pilotlight uses">
              {#each nodeSources as s (s.id)}
                <button
                  type="button"
                  role="radio"
                  aria-checked={st.nodeSource === s.id}
                  title={s.title}
                  class="rounded-[calc(var(--radius-ctl)-2px)] px-2.5 py-1 text-sm transition-colors duration-150 {st.nodeSource === s.id
                    ? 'bg-card-hi text-fg'
                    : 'text-muted hover:text-fg'}"
                  onclick={() => setNodeSource(s.id)}>{s.label}</button
                >
              {/each}
            </div>
            {#if t.installed.length > 1}
              <label class="flex items-center gap-2 text-sm text-muted">
                Pilotlight’s version
                <select
                  class="rounded-ctl border border-line bg-card-hi px-2 py-1 text-fg"
                  value={t.selected}
                  onchange={(e) => setNodeVersion(e.currentTarget.value)}
                >
                  {#each t.installed as f (f)}<option value={f}>{f}</option>{/each}
                </select>
              </label>
            {/if}
          </div>
        {/if}
      </div>

      <div class="flex shrink-0 items-center gap-2">
        {#if isInstalling}
          <Button variant="ghost" size="sm" onclick={cancel}>Cancel</Button>
        {:else}
          {#if t.canAddToPath}
            <Button
              variant="ghost"
              size="sm"
              disabled={busyRow === t.tool || installing !== null}
              title="Add Pilotlight’s copy to your user PATH so any new terminal finds it"
              onclick={() => addToPath(t.tool)}>Add to PATH</Button
            >
          {/if}
          {#if t.tool === 'php' && t.installed.length}
            <Button variant="ghost" size="sm" onclick={() => nav.go('php')}>PHP page</Button>
          {/if}
          {#if ((t.tool === 'mysql' || t.tool === 'postgresql' || t.tool === 'heidisql' || t.tool === 'adminer') && t.installed.length) || (t.tool === 'dbeaver' && t.health === 'ok')}
            <Button variant="ghost" size="sm" onclick={() => nav.go('databases')}>Databases page</Button>
          {/if}
          {#if (t.tool === 'redis' || t.tool === 'memcached' || t.tool === 'postgresql') && t.installed.length && services.list.find((s) => s.name === t.tool)?.enabled === false}
            <Button
              size="sm"
              title="Its service is off, so it is not on the Dashboard and Start all skips it"
              onclick={() => turnOn(t.tool, t.label)}>Turn the service on</Button
            >
          {/if}
          {#if t.install === 'download' && !(SINGLE.includes(t.tool) && t.installed.length)}
            <Button
              variant={t.health === 'missing' ? 'primary' : 'secondary'}
              size="sm"
              icon="download"
              disabled={installing !== null}
              aria-expanded={picking === t.tool}
              onclick={() => openPicker(t.tool)}>{t.installed.length ? 'Add version' : 'Install'}</Button
            >
          {:else if t.install === 'winget' && t.health !== 'ok'}
            <Button
              variant={t.health === 'optional' ? 'secondary' : 'primary'}
              size="sm"
              icon="download"
              disabled={installing !== null}
              title="Installs with winget; Windows may ask for permission"
              onclick={() => install(t.tool, null)}>{installVerb(t)}</Button
            >
          {/if}
        {/if}
      </div>
    </div>

    {#if picking === t.tool && !isInstalling}
      <div class="border-t border-line bg-surface/40 px-4 py-3 pl-10.5">
        {#if availableError}
          <p class="text-sm text-danger" role="alert">{availableError}</p>
          <div class="mt-2 flex gap-2">
            <Button size="sm" onclick={() => openPicker(t.tool, true)}>Try again</Button>
            {#if FROM_ZIP.includes(t.tool)}<Button size="sm" variant="ghost" onclick={() => installZip(t.tool)}>Use a zip I downloaded</Button>{/if}
          </div>
        {:else if !available[t.tool]}
          <p class="text-sm text-muted" role="status">Checking for versions...</p>
        {:else}
          <fieldset>
            <legend class="sr-only">Version to install</legend>
            <ul class="flex flex-col gap-0.5">
              {#each available[t.tool] ?? [] as v (v.folder + v.version)}
                <li>
                  <label class="flex items-center gap-3 rounded-ctl px-2 py-1.5 {v.installed ? 'text-faint' : 'cursor-pointer hover:bg-card-hi'}">
                    <input type="radio" name="ver-{t.tool}" value={v.version} disabled={v.installed} bind:group={chosen[t.tool]} class="accent-[var(--color-accent)]" />
                    <span class="flex-1">
                      {v.label}
                      {#if v.recommended}<span class="ml-1.5 rounded-full bg-accent-dim px-2 py-0.5 text-xs text-accent">Recommended</span>{/if}
                      {#if !v.verified && !v.installed}<span
                          class="ml-1.5 rounded-full border border-line px-2 py-0.5 text-xs text-muted"
                          title="The project publishes no checksum for this download, so Pilotlight can only rely on HTTPS. It's still downloaded from the project's official site."
                          >Unverified</span
                        >{/if}
                      {#if v.installed}<span class="ml-1.5 text-xs">installed</span>{/if}
                    </span>
                    <span class="text-xs text-faint">{[v.note, v.size ? bytes(v.size) : null].filter(Boolean).join(', ')}</span>
                  </label>
                </li>
              {/each}
            </ul>
          </fieldset>
          {#if t.tool === 'mysql'}
            <p class="mt-2 text-sm text-muted">
              Want MySQL itself? Oracle's site blocks automated downloads. Download the "Windows (x86, 64-bit), ZIP Archive" from
              dev.mysql.com, then choose it here.
            </p>
          {/if}
          <div class="mt-3 flex flex-wrap items-center gap-2">
            <Button variant="primary" size="sm" disabled={!chosen[t.tool]} onclick={() => install(t.tool, chosen[t.tool] ?? null)}>
              Install {available[t.tool]?.find((v) => v.version === chosen[t.tool])?.label ?? ''}
            </Button>
            {#if FROM_ZIP.includes(t.tool)}
              <Button size="sm" variant="ghost" onclick={() => installZip(t.tool)}>{t.tool === 'mysql' ? 'Install MySQL from a zip' : 'Use a zip I downloaded'}</Button>
            {/if}
            <Button size="sm" variant="ghost" onclick={() => openPicker(t.tool, true)}>Refresh list</Button>
          </div>
        {/if}
      </div>
    {/if}

    {#if isInstalling}
      <p class="truncate px-4 pb-3 pl-10.5 text-sm text-muted" aria-live="polite">
        {#if p !== null && progress}Downloading {p}% ({bytes(progress.done)} of {bytes(progress.total ?? 0)}){:else}{lastLine}{/if}
      </p>
      <div class="absolute inset-x-0 bottom-0 h-0.5 overflow-hidden bg-line" aria-hidden="true">
        {#if p !== null}
          <div class="h-full bg-accent transition-[width] duration-200" style:width="{p}%"></div>
        {:else}
          <div class="indeterminate h-full w-1/3 bg-accent"></div>
        {/if}
      </div>
    {:else if result}
      <div class="border-t border-line px-4 py-3 pl-10.5 text-sm">
        {#if result.error}
          <p class="text-danger" role="alert">{result.error}</p>
        {:else if result.report}
          <ul class="flex flex-col gap-1">
            {#each result.report.notes as n, i (i)}<li class="flex gap-2 text-muted"><Icon name="check" size={14} class="mt-0.5 shrink-0 text-ok" />{n}</li>{/each}
            {#each result.report.warnings as w, i (i)}<li class="flex gap-2 text-fg"><Icon name="alert" size={14} class="mt-0.5 shrink-0 text-accent" />{w}</li>{/each}
          </ul>
        {/if}
        <button type="button" class="mt-2 text-xs text-faint hover:text-fg" onclick={() => delete results[t.tool]}>Dismiss</button>
      </div>
    {/if}
  </li>
{/snippet}

{#if !st && loadError}
  <p class="text-danger" role="alert">Could not check the setup: {loadError}</p>
  <div class="mt-3"><Button onclick={refresh}>Try again</Button></div>
{:else if !st}
  <p class="text-muted" role="status">Checking what's installed...</p>
{:else}
  <div class="mx-auto flex max-w-3xl flex-col gap-6">
    {#if !st.rootValid}
      <section class="rounded-panel border border-accent/40 bg-card p-5" aria-labelledby="stack-folder">
        <h2 id="stack-folder" class="text-lg font-semibold">Choose where your stack lives</h2>
        <p class="mt-1 max-w-[60ch] text-muted">
          Pilotlight keeps PHP, Apache, the database, its tools and your sites in one folder. Create one here, or point Pilotlight at an existing
          Laragon folder in Settings.
        </p>
        <form
          class="mt-4 flex flex-wrap items-center gap-2"
          onsubmit={(e) => {
            e.preventDefault();
            void createRoot();
          }}
        >
          <label class="sr-only" for="root-input">Stack folder</label>
          <input id="root-input" class="mono min-w-64 flex-1 rounded-ctl border border-line bg-card-hi px-3 py-2" bind:value={rootInput} spellcheck="false" />
          <Button type="submit" variant="primary" disabled={creating || !rootInput.trim()}>Create folder</Button>
          <Button variant="ghost" onclick={() => nav.go('settings')}>Use an existing folder</Button>
        </form>
      </section>
    {:else}
      <section class="flex flex-wrap items-center justify-between gap-4">
        <div>
          <p class="text-lg">
            <span class="font-semibold">{readyCount} of {required.length}</span> ready
          </p>
          <p class="mt-0.5 text-sm text-muted">
            Installing into <span class="mono select-text">{st.root}\bin</span>{st.mode === 'laragon' ? ', alongside Laragon’s own' : ''}.
          </p>
          {#if cacert?.exists}
            <p class="mt-0.5 text-sm text-muted" title={cacert.path}>
              CA bundle for PHP’s HTTPS: {cacert.checkedAt ? `checked against curl.se ${relTime(cacert.checkedAt * 1000)}` : 'not checked yet'}, monthly.
              <button type="button" class="text-accent underline-offset-2 hover:underline disabled:text-faint" disabled={checkingCacert} onclick={checkCacertNow}
                >{checkingCacert ? 'Checking...' : 'Check now'}</button
              >
            </p>
          {/if}
        </div>
        <div class="flex items-center gap-2">
          <Button
            variant="ghost"
            size="sm"
            icon="restart"
            disabled={installing !== null}
            title="Checks what is installed and looks for newer versions"
            onclick={() => refresh().then(() => loadUpdates(true))}>Check again</Button
          >
          {#if missing.length}
            <Button variant="primary" icon="download" disabled={installing !== null} onclick={installMissing}>
              {queue.length ? `Installing ${queue.length} more...` : `Install missing (${missing.length})`}
            </Button>
          {/if}
        </div>
      </section>
    {/if}

    <section aria-labelledby="setup-stack">
      <h2 id="setup-stack" class="mb-2 text-lg">Stack</h2>
      {#if !st.rootValid}
        <p class="mb-2 text-sm text-muted">These install into the stack folder once it exists.</p>
      {/if}
      <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card">
        {#each STACK as id (id)}
          {@const t = byTool.get(id)}
          {#if t}{@render row(t)}{/if}
        {/each}
      </ul>
    </section>

    <section aria-labelledby="setup-db-tools">
      <h2 id="setup-db-tools" class="mb-1 text-lg">Database tools</h2>
      <p class="mb-2 text-sm text-muted">Optional. They open from the Databases page, logged in to Pilotlight's servers.</p>
      <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card">
        {#each DB_TOOLS as id (id)}
          {@const t = byTool.get(id)}
          {#if t}{@render row(t)}{/if}
        {/each}
      </ul>
    </section>

    <section aria-labelledby="setup-system">
      <h2 id="setup-system" class="mb-1 text-lg">Windows</h2>
      <p class="mb-2 text-sm text-muted">
        {st.winget ? 'System-wide installs through winget. Windows may ask for permission.' : 'winget is not available, so these need installing by hand.'}
      </p>
      <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card">
        {#each SYSTEM as id (id)}
          {@const t = byTool.get(id)}
          {#if t}{@render row(t)}{/if}
        {/each}
      </ul>
    </section>
  </div>
{/if}

<Dialog open={deleting !== null} title="Delete {deleting?.label ?? ''} {deleting?.folder ?? ''}" onclose={() => !deleteBusy && (deleting = null)} dismissable={!deleteBusy}>
  {#if deleting}
    <p class="text-sm text-muted">
      Moves the <span class="mono text-fg">{deleting.folder}</span> folder to the Recycle Bin, so you can restore it from there. Its config files (php.ini,
      my.ini and so on) go with it.
    </p>
    <p class="mt-2 text-sm text-muted">Pilotlight won't delete it while it's running, in use, pinned by a site or saved in a profile.</p>
    {#if deleteError}<p class="mt-3 text-sm text-danger" role="alert">{deleteError}</p>{/if}
  {/if}
  {#snippet footer()}
    <Button variant="ghost" disabled={deleteBusy} onclick={() => (deleting = null)}>Cancel</Button>
    <Button variant="danger" disabled={deleteBusy} onclick={confirmDelete}>{deleteBusy ? 'Deleting...' : 'Move to Recycle Bin'}</Button>
  {/snippet}
</Dialog>

<style>
  .indeterminate {
    animation: slide 1.4s ease-in-out infinite;
  }
  @keyframes slide {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(300%);
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .indeterminate {
      animation: none;
      width: 100%;
      opacity: 0.5;
    }
  }
</style>
