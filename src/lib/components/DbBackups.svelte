<script lang="ts">
  import { api, errorMessage } from '../api';
  import { bytes, relTime } from '../format';
  import { schedules } from '../stores/schedules.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { DatabasesState, DbBackupFile, DbBackupKind } from '../types';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';
  import ScheduleRow from './ScheduleRow.svelte';

  interface Props {
    st: DatabasesState;
    /** The server answers (restores need it). */
    up: boolean;
    /** Something on the page changed the backups: read the page again. */
    onchanged: () => Promise<void>;
  }
  let { st, up, onchanged }: Props = $props();

  const KIND: Record<DbBackupKind, string> = { manual: 'by hand', auto: 'automatic', beforeRestore: 'before a restore', beforeDrop: 'before a drop' };
  const SHOWN = 8;

  let now = $state(Date.now());
  $effect(() => {
    const t = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(t);
  });

  // ---- automatic backups (a built-in schedule) ----
  const auto = $derived(schedules.state?.schedules.find((s) => s.def.id === 'db-backups') ?? null);
  let enabling = $state(false);
  async function enable() {
    enabling = true;
    try {
      schedules.state = await api.enableDatabaseBackups();
      toasts.push('success', 'Automatic database backups are on');
    } catch (e) {
      toasts.push('error', `Automatic backups: ${errorMessage(e)}`);
    } finally {
      enabling = false;
    }
  }

  let keep = $state(5);
  $effect(() => {
    keep = st.backupKeep;
  });
  async function saveKeep() {
    const n = Math.round(keep);
    if (!Number.isFinite(n) || n < 1 || n === st.backupKeep) {
      keep = st.backupKeep;
      return;
    }
    try {
      const cfg = await api.getConfig();
      await api.setPrefs({ ...cfg.prefs, dbBackupKeep: n });
      await onchanged();
      void schedules.refresh();
    } catch (e) {
      toasts.push('error', `Keep backups: ${errorMessage(e)}`);
    }
  }

  // ---- the files ----
  let dbFilter = $state('');
  let showAll = $state(false);
  const databases = $derived([...new Set(st.backups.map((b) => b.database))].sort());
  const filtered = $derived(dbFilter ? st.backups.filter((b) => b.database === dbFilter) : st.backups);
  const shown = $derived(showAll ? filtered : filtered.slice(0, SHOWN));
  const total = $derived(filtered.reduce((n, b) => n + b.bytes, 0));

  function takenMs(b: DbBackupFile): number {
    return new Date(b.taken.replace(' ', 'T')).getTime();
  }

  let deleting = $state<string | null>(null);
  let armed = $state<string | null>(null);
  async function remove(b: DbBackupFile) {
    if (armed !== b.file) {
      armed = b.file;
      setTimeout(() => armed === b.file && (armed = null), 4000);
      return;
    }
    armed = null;
    deleting = b.file;
    try {
      await api.deleteDatabaseBackup(b.file);
      await onchanged();
    } catch (e) {
      toasts.push('error', `Delete ${b.file}: ${errorMessage(e)}`);
    } finally {
      deleting = null;
    }
  }

  // ---- restore ----
  let restoring = $state<DbBackupFile | null>(null);
  let backupFirst = $state(true);
  let restoreBusy = $state(false);
  let restoreError = $state<string | null>(null);
  const restoreDb = $derived(restoring ? (st.databases.find((d) => d.name === restoring!.database) ?? null) : null);

  function askRestore(b: DbBackupFile) {
    restoring = b;
    backupFirst = true;
    restoreError = null;
  }
  async function confirmRestore() {
    const b = restoring;
    if (!b) return;
    restoreBusy = true;
    restoreError = null;
    try {
      const r = await api.restoreDatabaseBackup(b.file, backupFirst);
      toasts.push('success', r.backup ? `Restored ${r.database}; how it was is in ${r.backup.path}` : `Restored ${r.database}`);
      restoring = null;
      await onchanged();
    } catch (e) {
      restoreError = errorMessage(e);
      await onchanged();
    } finally {
      restoreBusy = false;
    }
  }

  async function openFolder() {
    try {
      await api.openPath(st.backupsDir);
    } catch {
      toasts.push('info', `No backups yet. They go to ${st.backupsDir}`);
    }
  }
</script>

<section class="flex flex-col gap-3" aria-label="Backups">
  <div class="flex flex-wrap items-center gap-3">
    <h2 class="text-sm font-semibold tracking-wide text-muted uppercase">Backups</h2>
    <span class="flex-1"></span>
    {#if databases.length > 1}
      <label class="sr-only" for="backup-db">Show the backups of</label>
      <select id="backup-db" class="h-8 rounded-ctl border border-line bg-card px-2 text-sm text-fg" bind:value={dbFilter}>
        <option value="">Every database</option>
        {#each databases as d (d)}<option value={d}>{d}</option>{/each}
      </select>
    {/if}
    <Button size="sm" variant="ghost" icon="folder" onclick={openFolder}>Open folder</Button>
  </div>

  <div class="rounded-panel border border-line bg-card px-4">
    {#if auto}
      <ul aria-label="Automatic backups"><ScheduleRow s={auto} showPlace={false} /></ul>
    {:else}
      <div class="flex flex-wrap items-center gap-3 py-3">
        <Icon name="clock" size={16} class="text-muted" />
        <p class="min-w-0 flex-1 text-sm text-muted">
          Automatic backups are off. When on, Pilotlight dumps each user database (MySQL and PostgreSQL) every hour while it is open, keeps a dump only when the
          database changed, and keeps the newest few per database.
        </p>
        <Button size="sm" variant="primary" disabled={enabling || !st.server.canDump} title={st.server.canDump ? '' : `No ${st.engine === 'postgresql' ? 'pg_dump.exe' : 'mysqldump.exe'} next to the client`} onclick={enable}>
          {enabling ? 'Turning on...' : 'Turn on'}
        </Button>
      </div>
    {/if}
    <div class="flex flex-wrap items-center gap-2 border-t border-line py-2.5 text-sm text-muted">
      <label for="backup-keep">Automatic backups keep the newest</label>
      <input
        id="backup-keep"
        type="number"
        min="1"
        max="500"
        class="h-8 w-20 rounded-ctl border border-line bg-surface px-2 text-fg"
        bind:value={keep}
        onchange={saveKeep}
      />
      <span>per database. Backups made by hand, before a drop or before a restore are never removed by Pilotlight.</span>
    </div>
  </div>

  {#if !st.backups.length}
    <p class="text-sm text-muted">No backups yet. Back up a database above, or turn on automatic backups.</p>
  {:else}
    <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card" aria-label="Backup files">
      {#each shown as b (b.file)}
        <li class="flex items-center gap-4 px-4 py-2">
          <div class="min-w-0 flex-1">
            <p class="flex flex-wrap items-center gap-2">
              <span class="mono font-semibold">{b.database}</span>
              <span class="text-sm text-muted" title={b.taken}>{relTime(takenMs(b), now)}</span>
              <span class="rounded-full bg-card-hi px-2 py-0.5 text-xs text-faint">{KIND[b.kind]}</span>
            </p>
            <p class="mono truncate text-xs text-faint" title={b.path}>{b.file} · {bytes(b.bytes)}</p>
          </div>
          <div class="flex shrink-0 items-center gap-1">
            <Button size="sm" variant="ghost" icon="restart" disabled={!up || restoreBusy} title={up ? 'Put the database back as this backup has it' : `Start ${st.engine === 'postgresql' ? 'PostgreSQL' : 'MySQL'} to restore`} onclick={() => askRestore(b)}>
              Restore
            </Button>
            <Button
              size="sm"
              variant="ghost"
              icon="trash"
              class={armed === b.file ? 'text-danger' : 'hover:text-danger'}
              disabled={deleting !== null}
              aria-label="Delete {b.file}"
              onclick={() => remove(b)}
            >
              {deleting === b.file ? 'Deleting...' : armed === b.file ? 'Delete it?' : 'Delete'}
            </Button>
          </div>
        </li>
      {/each}
    </ul>
    <p class="flex items-center gap-3 text-xs text-faint">
      {filtered.length} backup{filtered.length === 1 ? '' : 's'}, {bytes(total)}
      {#if filtered.length > SHOWN}
        <button type="button" class="text-accent hover:underline" onclick={() => (showAll = !showAll)}>{showAll ? 'Show fewer' : `Show all ${filtered.length}`}</button>
      {/if}
    </p>
  {/if}
</section>

<Dialog open={restoring !== null} title="Restore {restoring?.database ?? ''}" onclose={() => !restoreBusy && (restoring = null)} dismissable={!restoreBusy}>
  {#if restoring}
    {@const b = restoring}
    <form
      id="restore-db"
      class="flex flex-col gap-3 text-sm"
      onsubmit={(e) => {
        e.preventDefault();
        void confirmRestore();
      }}
    >
      <p class="text-muted">
        Puts <span class="mono text-fg">{b.database}</span> back as it was on {b.taken}, from
      </p>
      <p class="mono -mt-1 text-xs break-all">{b.path}</p>
      {#if restoreDb}
        <p class="text-muted">
          The database is dropped first, so its {restoreDb.tables} table{restoreDb.tables === 1 ? '' : 's'} ({bytes(restoreDb.bytes)})
          {restoreDb.tables === 1 ? 'is' : 'are'} replaced, and tables made since the backup go.
        </p>
        <div class="flex flex-col gap-1">
          <label class="flex items-center gap-2">
            <input type="checkbox" class="size-4 accent-accent" bind:checked={backupFirst} disabled={restoreBusy} />
            Back up {b.database} as it is now first
          </label>
          <p class="mono pl-6 text-xs break-all text-faint">{st.backupsDir}\{b.database}-…-before-restore{st.engine === 'postgresql' ? '.pg.sql' : '.sql'}</p>
        </div>
        {#if restoreDb.sites.length}
          <p class="flex items-start gap-2 text-accent">
            <Icon name="alert" size={14} class="mt-0.5" />
            {restoreDb.sites.join(', ')} {restoreDb.sites.length === 1 ? 'uses' : 'use'} this database.
          </p>
        {/if}
      {:else}
        <p class="text-muted">{b.database} does not exist now; the restore creates it.</p>
      {/if}
      {#if restoreError}<p class="text-danger" role="alert">{restoreError}</p>{/if}
    </form>
  {/if}
  {#snippet footer()}
    <Button variant="ghost" disabled={restoreBusy} onclick={() => (restoring = null)}>Cancel</Button>
    <Button variant="danger" type="submit" form="restore-db" disabled={restoreBusy}>
      {restoreBusy ? (backupFirst && restoreDb ? 'Backing up and restoring...' : 'Restoring...') : 'Restore'}
    </Button>
  {/snippet}
</Dialog>
