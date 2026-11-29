<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage } from '../lib/api';
  import Button from '../lib/components/Button.svelte';
  import DbBackups from '../lib/components/DbBackups.svelte';
  import Dialog from '../lib/components/Dialog.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import MysqlResetDialog from '../lib/components/MysqlResetDialog.svelte';
  import { bytes } from '../lib/format';
  import { nav } from '../lib/stores/nav.svelte';
  import { schedules } from '../lib/stores/schedules.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { sites } from '../lib/stores/sites.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { DatabasesState, DbEngine, DbInfo } from '../lib/types';

  const ENGINE_LABEL: Record<DbEngine, string> = { mysql: 'MySQL', postgresql: 'PostgreSQL' };
  const ENGINE_KEY = 'pilotlight.dbEngine';

  let st = $state<DatabasesState | null>(null);
  /** The server shown; remembered between visits. */
  let engine = $state<DbEngine>(localStorage.getItem(ENGINE_KEY) === 'postgresql' ? 'postgresql' : 'mysql');
  const label = $derived(ENGINE_LABEL[engine]);
  let loadError = $state<string | null>(null);
  let loading = $state(false);
  /** What is running right now ("start", "create", "backup:<db>", "site:<name>", ...), one at a time. */
  let busy = $state<string | null>(null);

  let filter = $state('');
  let showSystem = $state(false);
  let newName = $state('');
  // MySQL login form (when the server refuses the saved login)
  let loginUser = $state('root');
  let loginPassword = $state('');
  let resetOpen = $state(false);
  // drop dialog
  let dropping = $state<DbInfo | null>(null);
  let dropConfirm = $state('');
  let dropBackup = $state(true);
  let dropError = $state<string | null>(null);

  async function refresh() {
    loading = true;
    try {
      st = await api.listDatabases(engine);
      loadError = null;
      // the remembered server is gone (PostgreSQL removed): show the one there is
      if (!st.engines.includes(engine)) {
        engine = st.engines[0] ?? 'mysql';
        st = await api.listDatabases(engine);
      }
      if (st.server.state === 'login') loginUser = st.server.user;
    } catch (e) {
      loadError = errorMessage(e);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    void refresh();
    void schedules.refresh();
  });
  // an automatic backup run adds files: read them again when it ends
  // (undefined: the schedules were not read yet, so there is nothing to compare with)
  let lastAutoRun: number | null | undefined = undefined;
  $effect(() => {
    if (!schedules.state) return;
    const started = schedules.state.schedules.find((s) => s.def.id === 'db-backups')?.last?.started ?? null;
    if (lastAutoRun !== undefined && started !== null && started !== lastAutoRun) void refresh();
    lastAutoRun = started;
  });

  function pick(e: DbEngine) {
    if (e === engine || busy !== null) return;
    engine = e;
    localStorage.setItem(ENGINE_KEY, e);
    st = null;
    filter = '';
    void refresh();
  }

  async function run(id: string, label: string, fn: () => Promise<unknown>) {
    busy = id;
    try {
      await fn();
    } catch (e) {
      toasts.push('error', `${label}: ${errorMessage(e)}`);
    } finally {
      busy = null;
    }
  }

  const server = $derived(st?.server ?? null);
  const up = $derived(server?.state === 'ok');
  const tools = $derived(st?.tools ?? null);
  const hasTool = $derived(!!tools && (!!server?.heidisql || !!tools.adminer || tools.dbeaver));

  async function fixAdminer() {
    if (!tools) return;
    if (tools.adminerFix === 'apply') {
      await run('adminer-fix', 'Apply', () => sites.apply());
    } else if (tools.adminerFix === 'start') {
      await run('adminer-fix', `Start ${tools.webServer}`, () => services.start(tools.webServer));
    }
    await refresh();
  }
  const missingSites = $derived((st?.sites ?? []).filter((s) => !s.exists && !s.problem));
  const otherSites = $derived((st?.sites ?? []).filter((s) => s.problem));
  const userDbs = $derived((st?.databases ?? []).filter((d) => !d.system));
  const shown = $derived(
    (st?.databases ?? []).filter((d) => (showSystem || !d.system) && d.name.toLowerCase().includes(filter.trim().toLowerCase())),
  );
  const nameProblem = $derived.by(() => {
    const n = newName.trim();
    if (!n) return null;
    const max = engine === 'postgresql' ? 63 : 64;
    if (n.length > max) return `At most ${max} characters`;
    if (!/^[A-Za-z0-9_$-]+$/.test(n)) return 'Use letters, digits, _ and -';
    if ((st?.databases ?? []).some((d) => d.name.toLowerCase() === n.toLowerCase())) return 'Already exists';
    return null;
  });

  const dotClass = $derived(
    !server ? 'bg-faint' : server.state === 'ok' ? (server.external ? 'bg-accent' : 'bg-ok') : server.state === 'stopped' ? 'bg-faint' : 'bg-danger',
  );

  function create() {
    const n = newName.trim();
    if (!n || nameProblem) return;
    void run('create', 'Create database', async () => {
      st = await api.createDatabase(engine, n);
      newName = '';
      toasts.push('success', `Created ${n}`);
    });
  }

  function backup(d: DbInfo) {
    void run(`backup:${d.name}`, `Back up ${d.name}`, async () => {
      const b = await api.backupDatabase(engine, d.name);
      toasts.push('success', `Backed up ${d.name} (${bytes(b.bytes)})`);
      await refresh();
    });
  }

  function askDrop(d: DbInfo) {
    dropping = d;
    dropConfirm = '';
    dropBackup = server?.canDump ?? false;
    dropError = null;
  }

  async function confirmDrop() {
    const d = dropping;
    if (!d || dropConfirm !== d.name) return;
    busy = `drop:${d.name}`;
    dropError = null;
    try {
      const b = await api.dropDatabase(engine, d.name, dropConfirm, dropBackup);
      toasts.push('success', b ? `Dropped ${d.name}; the backup is ${b.path}` : `Dropped ${d.name}`);
      dropping = null;
      await refresh();
    } catch (e) {
      dropError = errorMessage(e);
    } finally {
      busy = null;
    }
  }

  async function saveLogin(e: SubmitEvent) {
    e.preventDefault();
    await run('login', 'MySQL login', async () => {
      const cfg = await api.getConfig();
      await api.setPrefs({ ...cfg.prefs, mysqlUser: loginUser.trim() || 'root', mysqlPassword: loginPassword });
      loginPassword = '';
      await refresh();
    });
  }
</script>

{#if st === null && loadError}
  <EmptyState icon="database" title="Could not check the databases">
    <p>{loadError}</p>
    <div class="mt-3"><Button onclick={refresh}>Try again</Button></div>
  </EmptyState>
{:else if st === null || server === null}
  <p class="text-muted" role="status">Asking {label}...</p>
{:else}
  <div class="mx-auto flex max-w-5xl flex-col gap-4">
    {#if st.engines.length > 1}
      <div class="flex gap-1 self-start rounded-ctl border border-line bg-card p-1" role="group" aria-label="Database server">
        {#each st.engines as e (e)}
          <button
            type="button"
            class="h-8 rounded-ctl px-3 text-sm {e === engine ? 'bg-accent-dim text-accent' : 'text-muted hover:text-fg'}"
            aria-pressed={e === engine}
            disabled={busy !== null}
            onclick={() => pick(e)}>{ENGINE_LABEL[e]}</button
          >
        {/each}
      </div>
    {/if}
    <section class="flex flex-wrap items-center gap-x-4 gap-y-3 rounded-panel border border-line bg-card px-4 py-3" aria-label="Database server">
      <span class="size-2.5 shrink-0 rounded-full {dotClass}"></span>
      <div class="min-w-0 flex-1">
        <p class="font-medium">{server.version ?? label}</p>
        <p class="text-sm text-muted">{server.detail}</p>
      </div>
      {#if server.state === 'stopped'}
        <Button
          variant="primary"
          icon="play"
          disabled={busy !== null}
          onclick={() =>
            run('start', `Start ${label}`, async () => {
              await api.startDatabaseServer(engine);
              await refresh();
            })}
        >
          {busy === 'start' ? 'Starting...' : `Start ${label}`}
        </Button>
      {:else if server.state === 'noServer'}
        <Button variant="primary" icon="download" onclick={() => nav.go('setup')}>Open Setup</Button>
      {:else if server.state === 'unreachable'}
        <Button variant="ghost" icon="logs" onclick={() => nav.showLogs(engine)}>{label} logs</Button>
      {/if}
      {#if up && tools}
        {#if server.heidisql}
          <Button icon="external" onclick={() => run('heidi', 'HeidiSQL', () => api.openHeidisql())}>HeidiSQL</Button>
        {/if}
        {#if tools.adminer}
          <Button
            icon="external"
            disabled={!!tools.adminerProblem}
            title={tools.adminerProblem ?? `Opens ${tools.adminer} in the browser`}
            onclick={() => run('adminer', 'Adminer', () => api.openAdminer(engine))}>Adminer</Button
          >
        {/if}
        {#if tools.dbeaver}
          <Button icon="external" onclick={() => run('dbeaver', 'DBeaver', () => api.openDbeaver(engine))}>DBeaver</Button>
        {/if}
        {#if !hasTool}
          <Button variant="ghost" icon="download" title="HeidiSQL, Adminer or DBeaver" onclick={() => nav.go('setup')}>Get a database tool</Button>
        {/if}
      {/if}
      <Button variant="ghost" icon="restart" disabled={loading} onclick={refresh}>Refresh</Button>
    </section>

    {#if up && tools?.adminer && tools.adminerProblem}
      <section class="flex flex-wrap items-center gap-2 rounded-panel border border-line bg-card px-4 py-2 text-sm" aria-label="Adminer">
        <Icon name="alert" size={14} class="shrink-0 text-accent" />
        <span class="text-muted">{tools.adminerProblem}</span>
        {#if tools.adminerFix}
          <Button size="sm" class="ml-auto" disabled={busy !== null || sites.applying} onclick={fixAdminer}>
            {busy === 'adminer-fix' ? 'Working...' : tools.adminerFix === 'apply' ? 'Apply' : `Start ${tools.webServer === 'nginx' ? 'Nginx' : 'Apache'}`}
          </Button>
        {/if}
      </section>
    {/if}

    {#if server.state === 'login' && engine === 'mysql'}
      <form class="flex flex-wrap items-center gap-2 rounded-panel border border-line bg-card px-4 py-3 text-sm" onsubmit={saveLogin}>
        <span class="text-muted">MySQL login</span>
        <input class="mono h-8 w-32 rounded-ctl border border-line bg-surface px-2 text-fg" bind:value={loginUser} aria-label="MySQL user" spellcheck="false" autocomplete="off" />
        <input
          type="password"
          class="mono h-8 w-48 rounded-ctl border border-line bg-surface px-2 text-fg placeholder:text-faint"
          bind:value={loginPassword}
          aria-label="MySQL password"
          placeholder="password"
          autocomplete="off"
        />
        <Button size="sm" type="submit" disabled={busy !== null}>{busy === 'login' ? 'Checking...' : 'Save and check'}</Button>
        <Button size="sm" variant="ghost" disabled={busy !== null} onclick={() => (resetOpen = true)}>Forgot it? Reset</Button>
        <span class="w-full text-xs text-faint">Saved in Settings; new sites get it in their .env.</span>
      </form>
    {/if}

    {#if up}
      {#if missingSites.length}
        <section class="flex flex-col gap-2 rounded-panel border border-accent/40 bg-accent-dim px-4 py-3" aria-label="Sites without their database">
          {#each missingSites as s (s.site)}
            <div class="flex items-center gap-3 text-sm">
              <Icon name="alert" size={14} class="text-accent" />
              <span class="min-w-0 flex-1">
                <span class="font-medium">{s.domain}</span> uses <span class="mono">{s.database}</span>, which does not exist.
              </span>
              <Button
                size="sm"
                variant="primary"
                disabled={busy !== null}
                onclick={() =>
                  run(`site:${s.site}`, `Create ${s.database}`, async () => {
                    const db = await api.createSiteDatabase(s.site);
                    toasts.push('success', `Created ${db} for ${s.domain}`);
                    await refresh();
                  })}
              >
                {busy === `site:${s.site}` ? 'Creating...' : `Create ${s.database}`}
              </Button>
            </div>
          {/each}
        </section>
      {/if}

      <div class="flex flex-wrap items-center gap-3">
        <form
          class="flex items-center gap-2"
          onsubmit={(e) => {
            e.preventDefault();
            create();
          }}
        >
          <label class="sr-only" for="new-db">New database name</label>
          <input
            id="new-db"
            class="mono h-9 w-56 rounded-ctl border bg-card px-3 text-fg placeholder:text-faint {nameProblem ? 'border-danger/60' : 'border-line'}"
            placeholder="new_database"
            spellcheck="false"
            autocomplete="off"
            aria-invalid={!!nameProblem}
            bind:value={newName}
          />
          <Button type="submit" icon="plus" disabled={!newName.trim() || !!nameProblem || busy !== null}>
            {busy === 'create' ? 'Creating...' : 'Create'}
          </Button>
          {#if nameProblem}<span class="text-sm text-danger">{nameProblem}</span>{/if}
        </form>
        <span class="flex-1"></span>
        {#if userDbs.length > 6}
          <label class="sr-only" for="db-filter">Filter databases</label>
          <input
            id="db-filter"
            class="h-9 w-52 rounded-ctl border border-line bg-card px-3 text-fg placeholder:text-faint"
            placeholder="Filter {userDbs.length} databases"
            bind:value={filter}
          />
        {/if}
        <label class="flex items-center gap-2 text-sm text-muted">
          <input type="checkbox" class="size-4 accent-accent" bind:checked={showSystem} />
          System databases
        </label>
      </div>

      {#if shown.length === 0}
        <EmptyState icon="database" title={filter ? 'Nothing matches' : 'No databases yet'}>
          {#if !filter}
            Create one above, or create a Laravel site with {label} and Pilotlight makes its database.
          {/if}
        </EmptyState>
      {:else}
        <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card">
          {#each shown as d (d.name)}
            <li class="flex items-center gap-4 px-4 py-2.5">
              <div class="min-w-0 flex-1">
                <p class="flex flex-wrap items-center gap-2">
                  <span class="mono font-semibold {d.system ? 'text-muted' : ''}">{d.name}</span>
                  {#if d.system}
                    <span class="rounded-full bg-card-hi px-2 py-0.5 text-xs text-faint">system</span>
                  {/if}
                  {#each d.sites as domain (domain)}
                    <span class="rounded-full bg-accent-dim px-2 py-0.5 text-xs text-accent" title="{domain}'s .env uses this database">{domain}</span>
                  {/each}
                </p>
                <p class="text-xs text-faint">
                  {d.tables} table{d.tables === 1 ? '' : 's'} · {bytes(d.bytes)}
                </p>
              </div>
              <div class="flex shrink-0 items-center gap-1">
                {#if server.heidisql}
                  <Button size="sm" variant="ghost" icon="external" onclick={() => run('heidi', 'HeidiSQL', () => api.openHeidisql(d.name))}>
                    HeidiSQL
                  </Button>
                {/if}
                {#if tools?.adminer && !tools.adminerProblem}
                  <Button size="sm" variant="ghost" icon="external" onclick={() => run('adminer', 'Adminer', () => api.openAdminer(engine, d.name))}>
                    Adminer
                  </Button>
                {/if}
                {#if tools?.dbeaver}
                  <Button size="sm" variant="ghost" icon="external" onclick={() => run('dbeaver', 'DBeaver', () => api.openDbeaver(engine, d.name))}>
                    DBeaver
                  </Button>
                {/if}
                {#if server.canDump}
                  <Button size="sm" variant="ghost" icon="download" disabled={busy !== null} onclick={() => backup(d)}>
                    {busy === `backup:${d.name}` ? 'Backing up...' : 'Back up'}
                  </Button>
                {/if}
                {#if !d.system}
                  <Button size="sm" variant="ghost" icon="trash" class="hover:text-danger" disabled={busy !== null} aria-label="Drop {d.name}" onclick={() => askDrop(d)}>
                    Drop
                  </Button>
                {/if}
              </div>
            </li>
          {/each}
        </ul>
      {/if}

      {#if otherSites.length}
        <p class="text-xs text-faint">
          Not on this server:
          {#each otherSites as s, i (s.site)}{i ? ' · ' : ''}{s.domain} ({s.problem}){/each}
        </p>
      {/if}
    {/if}

    {#if server.state !== 'noServer'}
      <DbBackups {st} {up} onchanged={refresh} />
    {/if}
  </div>
{/if}

<Dialog open={dropping !== null} title="Drop {dropping?.name ?? ''}" onclose={() => busy === null && (dropping = null)} dismissable={busy === null}>
  {#if dropping}
    {@const d = dropping}
    <form
      id="drop-db"
      class="flex flex-col gap-3"
      onsubmit={(e) => {
        e.preventDefault();
        void confirmDrop();
      }}
    >
      <p class="text-sm text-muted">
        Deletes <span class="mono text-fg">{d.name}</span> and its {d.tables} table{d.tables === 1 ? '' : 's'} ({bytes(d.bytes)}). This can't be undone
        {server?.canDump ? 'without a backup' : ''}.
      </p>
      {#if d.sites.length}
        <p class="flex items-start gap-2 text-sm text-accent">
          <Icon name="alert" size={14} class="mt-0.5" />
          {d.sites.join(', ')} {d.sites.length === 1 ? 'uses' : 'use'} this database.
        </p>
      {/if}
      <label class="flex flex-col gap-1 text-sm">
        <span class="text-muted">Type <span class="mono text-fg">{d.name}</span> to confirm</span>
        <input class="mono h-9 rounded-ctl border border-line bg-surface px-3 text-fg" bind:value={dropConfirm} spellcheck="false" autocomplete="off" disabled={busy !== null} />
      </label>
      {#if server?.canDump}
        <div class="flex flex-col gap-1">
          <label class="flex items-center gap-2 text-sm">
            <input type="checkbox" class="size-4 accent-accent" bind:checked={dropBackup} disabled={busy !== null} />
            Back it up first
          </label>
          <p class="mono pl-6 text-xs break-all text-faint">{st?.backupsDir}</p>
        </div>
      {/if}
      {#if dropError}<p class="text-sm text-danger" role="alert">{dropError}</p>{/if}
    </form>
  {/if}
  {#snippet footer()}
    <Button variant="ghost" disabled={busy !== null} onclick={() => (dropping = null)}>Cancel</Button>
    <Button variant="danger" type="submit" form="drop-db" disabled={busy !== null || dropConfirm !== dropping?.name}>
      {busy?.startsWith('drop:') ? (dropBackup ? 'Backing up and dropping...' : 'Dropping...') : 'Drop database'}
    </Button>
  {/snippet}
</Dialog>

<MysqlResetDialog open={resetOpen} onclose={() => (resetOpen = false)} ondone={() => void refresh()} />
