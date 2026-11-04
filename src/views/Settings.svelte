<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage } from '../lib/api';
  import Button from '../lib/components/Button.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import { php } from '../lib/stores/php.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { AppConfig } from '../lib/types';

  let config = $state<AppConfig | null>(null);
  let loadError = $state<string | null>(null);
  let rootInput = $state('');
  let saving = $state(false);
  let rootError = $state<string | null>(null);
  let reloading = $state(false);

  const folders = $derived(
    config
      ? [
          { label: 'Stack root', path: config.root },
          { label: 'Kiln home', path: config.home },
          { label: 'Services', path: config.servicesDir },
          { label: 'Scripts', path: config.scriptsDir },
          { label: 'Logs', path: config.logsDir },
          { label: 'Backups', path: config.backupsDir },
        ].filter((f) => f.path !== '')
      : [],
  );

  onMount(async () => {
    try {
      config = await api.getConfig();
      rootInput = config.root;
    } catch (e) {
      loadError = errorMessage(e);
    }
  });

  async function saveRoot(ev: SubmitEvent) {
    ev.preventDefault();
    const value = rootInput.trim();
    if (value === '') {
      rootError = 'Enter the folder that contains your bin folder, for example C:\\kiln or C:\\laragon.';
      return;
    }
    saving = true;
    rootError = null;
    try {
      config = await api.setRoot(value);
      rootInput = config.root;
      if (config.rootValid) {
        toasts.push('success', `Stack root set to ${config.root}`);
        await services.refresh();
        void php.refresh();
      } else {
        rootError = `No bin folder with services was found in ${config.root}. Check the path and try again.`;
      }
    } catch (e) {
      rootError = errorMessage(e);
    } finally {
      saving = false;
    }
  }

  async function open(path: string) {
    try {
      await api.openPath(path);
    } catch (e) {
      toasts.push('error', `Open folder: ${errorMessage(e)}`);
    }
  }

  async function reload() {
    reloading = true;
    const ok = await services.refresh();
    reloading = false;
    if (!ok) return; // refresh already toasted the error
    const broken = services.list.filter((s) => s.error);
    if (broken.length) toasts.push('error', `${broken.length} manifest(s) have errors: ${broken.map((s) => s.name).join(', ')}`);
    else toasts.push('success', `Reloaded ${services.list.length} service manifest${services.list.length === 1 ? '' : 's'}`);
  }
</script>

{#if loadError}
  <p class="text-ember" role="alert">Could not read settings: {loadError}</p>
{:else if config === null}
  <p class="text-ash" role="status">Loading settings...</p>
{:else}
  <div class="mx-auto flex max-w-3xl flex-col gap-6">
    {#if !config.rootValid}
      <section class="rounded-panel border border-amber/50 bg-amber-dim p-5" aria-labelledby="onboard">
        <h2 id="onboard" class="text-xl">Choose your root folder</h2>
        <p class="mt-1.5 max-w-prose text-bisque">
          Kiln looks for <span class="mono">bin\&lt;service&gt;\&lt;version&gt;</span> inside one root folder, such as
          <span class="mono">C:\kiln</span> or an existing <span class="mono">C:\laragon</span>. Kiln never downloads
          binaries: put Apache, MySQL, PHP and the rest there first, then enter the folder below.
        </p>
      </section>
    {/if}

    {#if config.homeFallback}
      <div class="flex items-start gap-3 rounded-panel border border-amber/40 bg-amber-dim px-4 py-3" role="alert">
        <span class="mt-0.5 text-amber"><Icon name="alert" size={16} /></span>
        <p class="text-bisque">
          Kiln cannot write next to its own exe, so it keeps its data in
          <span class="mono break-all select-text">{config.home}</span> instead.
        </p>
      </div>
    {/if}

    <section aria-labelledby="root-h">
      <div class="mb-2 flex items-center gap-3">
        <h2 id="root-h" class="text-lg">Stack root</h2>
        <span
          class="rounded-full px-2.5 py-0.5 text-xs {config.mode === 'laragon'
            ? 'bg-celadon-dim text-celadon'
            : 'bg-clay-hi text-slip'}"
        >
          {config.mode === 'laragon' ? 'Laragon-compatible' : 'Standalone'}
        </span>
      </div>
      <form class="flex flex-col gap-2" onsubmit={saveRoot}>
        <div class="flex gap-2">
          <input
            type="text"
            class="mono h-9 min-w-0 flex-1 rounded-ctl border bg-soot px-3 text-bisque placeholder:text-dust {rootError
              ? 'border-ember'
              : 'border-seam'}"
            placeholder="C:\kiln"
            aria-label="Stack root folder"
            aria-invalid={rootError ? 'true' : undefined}
            aria-describedby="root-msg"
            autocomplete="off"
            spellcheck="false"
            bind:value={rootInput}
          />
          <Button type="submit" variant="primary" disabled={saving}>{saving ? 'Checking...' : 'Save root'}</Button>
        </div>
        <p id="root-msg" class="min-h-5 text-sm {rootError ? 'text-ember' : config.rootValid ? 'text-celadon' : 'text-ash'}">
          {#if rootError}
            {rootError}
          {:else if config.rootValid}
            Root is valid. {config.mode === 'laragon' ? 'laragon.ini found, so Kiln keeps it in step.' : 'No laragon.ini here, so Kiln manages everything itself.'}
          {:else}
            Enter a folder to get started.
          {/if}
        </p>
      </form>
    </section>

    <section aria-labelledby="folders-h">
      <h2 id="folders-h" class="mb-2 text-lg">Folders</h2>
      <ul class="divide-y divide-seam overflow-hidden rounded-panel border border-seam bg-clay">
        {#each folders as f (f.label)}
          <li class="flex items-center gap-4 px-4 py-2.5">
            <div class="min-w-0 flex-1">
              <p>{f.label}</p>
              <p class="mono truncate text-xs text-dust" title={f.path}>{f.path}</p>
            </div>
            <Button size="sm" icon="folder" onclick={() => open(f.path)} aria-label="Open {f.label} folder">Open</Button>
          </li>
        {/each}
      </ul>
    </section>

    <section aria-labelledby="manifests-h">
      <h2 id="manifests-h" class="mb-2 text-lg">Service manifests</h2>
      <p class="mb-3 max-w-prose text-ash">
        Edit a manifest in the services folder, then reload to pick up the change without restarting Kiln.
      </p>
      <Button icon="restart" disabled={reloading} onclick={reload}>Reload manifests</Button>
    </section>
  </div>
{/if}
