<script lang="ts">
  import { api, errorMessage, isBusyError } from '../api';
  import { php } from '../stores/php.svelte';
  import { services } from '../stores/services.svelte';
  import { stack } from '../stores/stack.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { PhpIniInfo } from '../types';
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';

  interface Props {
    folder: string;
    active: boolean;
  }
  let { folder, active }: Props = $props();

  let info = $state<PhpIniInfo | null>(null);
  let loadError = $state<string | null>(null);
  let busy = $state<string | null>(null);
  let filter = $state('');
  /** Something changed since the panel opened: PHP processes need a restart to see it. */
  let dirty = $state(false);

  $effect(() => {
    const f = folder;
    let stale = false;
    api.phpIniInfo(f).then(
      (i) => {
        if (!stale) info = i;
      },
      (e) => {
        if (!stale) loadError = errorMessage(e);
      },
    );
    return () => {
      stale = true;
    };
  });

  const shown = $derived(
    (info?.extensions ?? []).filter((e) => e.name.includes(filter.trim().toLowerCase())),
  );
  const enabledCount = $derived(info?.extensions.filter((e) => e.enabled).length ?? 0);
  const apacheUp = $derived(services.statusOf('apache')?.state === 'running');

  async function run(label: string, key: string, op: () => Promise<PhpIniInfo>) {
    busy = key;
    try {
      info = await op();
      dirty = true;
      void php.refresh(); // hasIni badge
    } catch (e) {
      toasts.push(isBusyError(e) ? 'info' : 'error', `${label}: ${isBusyError(e) ? 'another operation is running' : errorMessage(e)}`);
    } finally {
      busy = null;
    }
  }

  function create(template: string) {
    void run('Create php.ini', `create:${template}`, () => api.createPhpIni(folder, template));
  }
  function toggle(name: string, enabled: boolean) {
    void run(`${enabled ? 'Enable' : 'Disable'} ${name}`, name, () => api.setPhpExtension(folder, name, enabled));
  }
  async function openIni() {
    if (!info) return;
    try {
      await api.openPath(info.path);
    } catch (e) {
      toasts.push('error', errorMessage(e));
    }
  }
</script>

<div class="flex flex-col gap-3 border-t border-line bg-surface/40 px-5 py-4">
  {#if loadError}
    <p class="text-danger">{loadError}</p>
  {:else if !info}
    <p class="text-muted" role="status">Reading php.ini...</p>
  {:else if !info.exists}
    <div class="flex flex-col gap-2">
      <p>
        This PHP has no <span class="mono">php.ini</span>, so it runs on built-in defaults with no extensions loaded
        (Laravel will not boot without mbstring, openssl and pdo_mysql).
      </p>
      <p class="text-sm text-muted">
        Pilotlight copies a template, points <span class="mono">extension_dir</span> at this folder's
        <span class="mono">ext</span>, and switches on the extensions a Laravel app needs.
      </p>
      <div class="flex gap-2">
        {#each info.templates as t (t)}
          <Button
            variant={t === 'development' ? 'primary' : 'secondary'}
            size="sm"
            disabled={busy !== null || stack.busy}
            onclick={() => create(t)}
          >
            Create from {t}
          </Button>
        {:else}
          <p class="text-danger">No php.ini-development or php.ini-production template in this folder.</p>
        {/each}
      </div>
    </div>
  {:else}
    <div class="flex flex-wrap items-center gap-3">
      <span class="text-sm text-muted">{enabledCount} of {info.extensions.length} extensions on</span>
      <label class="sr-only" for="ext-filter-{folder}">Filter extensions</label>
      <input
        id="ext-filter-{folder}"
        class="h-control-sm w-44 rounded-ctl border border-line bg-card px-2 text-sm text-fg placeholder:text-faint"
        placeholder="Filter"
        bind:value={filter}
      />
      <button type="button" class="ml-auto inline-flex items-center gap-1 text-sm text-muted hover:text-fg" onclick={openIni}>
        <Icon name="folder" size={14} /> Show php.ini
      </button>
    </div>

    <ul class="grid grid-cols-[repeat(auto-fill,minmax(9.5rem,1fr))] gap-1.5" aria-label="Extensions">
      {#each shown as e (e.name)}
        <li>
          <label
            class="flex h-8 cursor-pointer items-center gap-2 rounded-ctl border px-2 text-sm transition-colors {e.enabled
              ? 'border-ok/40 bg-ok-dim text-ok'
              : 'border-line bg-card text-muted hover:text-fg'} {busy === e.name ? 'opacity-60' : ''}"
            title={!e.available ? `php_${e.name}.dll is missing: turn this off to silence PHP's startup warning` : e.zend ? 'zend_extension' : undefined}
          >
            <input
              type="checkbox"
              class="accent-[var(--color-ok)]"
              checked={e.enabled}
              disabled={busy !== null || stack.busy || (!e.available && !e.enabled)}
              onchange={(ev) => toggle(e.name, ev.currentTarget.checked)}
            />
            <span class="mono truncate {!e.available ? 'text-danger line-through' : ''}">{e.name}</span>
          </label>
        </li>
      {/each}
    </ul>

    {#if dirty}
      <div class="flex items-center gap-3 text-sm text-muted" role="status">
        Saved. New terminals pick this up straight away{active && apacheUp ? '; Apache needs a restart' : ''}.
        {#if active && apacheUp}
          <Button size="sm" icon="restart" disabled={stack.busy} onclick={() => services.restart('apache').then(() => (dirty = false))}>
            Restart Apache
          </Button>
        {/if}
      </div>
    {/if}
  {/if}
</div>
