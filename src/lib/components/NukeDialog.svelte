<script lang="ts">
  import { untrack } from 'svelte';
  import { api, errorMessage } from '../api';
  import { nav } from '../stores/nav.svelte';
  import { services } from '../stores/services.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { NukePreview, NukeReport, ProcessRef } from '../types';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';

  type Phase = 'loading' | 'preview' | 'confirm' | 'running' | 'report' | 'failed';
  let phase = $state<Phase>('loading');
  let preview = $state<NukePreview | null>(null);
  let report = $state<NukeReport | null>(null);
  let failure = $state('');

  $effect(() => {
    if (!nav.nukeOpen) return;
    // Reopened while a nuke is still running: keep showing it, never restart the preview.
    if (untrack(() => phase) === 'running') return;
    phase = 'loading';
    preview = null;
    report = null;
    api.previewNuke().then(
      (p) => {
        preview = p;
        phase = 'preview';
      },
      (e) => {
        failure = errorMessage(e);
        phase = 'failed';
        toasts.push('error', `Nuke preview: ${failure}`);
      },
    );
  });

  const nothing = $derived(preview !== null && preview.targets.length === 0 && preview.pathEntries.length === 0);

  async function confirm() {
    phase = 'running';
    nav.nukeRunning = true;
    try {
      report = await api.nuke();
      phase = 'report';
    } catch (e) {
      failure = errorMessage(e);
      phase = 'failed';
      toasts.push('error', `Nuke: ${failure}`);
    } finally {
      nav.nukeRunning = false;
      void services.refresh();
    }
  }

  function close() {
    if (phase === 'running') return;
    nav.nukeOpen = false;
  }

  function label(p: ProcessRef): string {
    return p.service ? `${p.name} (Windows service ${p.service})` : p.name;
  }
</script>

{#snippet proc(p: ProcessRef, note?: string)}
  <li class="flex items-baseline justify-between gap-3 py-1">
    <span class="min-w-0">
      <span class="font-medium">{label(p)}</span>
      <span class="mono text-xs text-dust">PID {p.pid}</span>
      {#if p.exe}<span class="mono block truncate text-xs text-dust">{p.exe}</span>{/if}
    </span>
    {#if note}<span class="shrink-0 text-xs text-ash">{note}</span>{/if}
  </li>
{/snippet}

<Dialog open={nav.nukeOpen} title="Nuke the stack" onclose={close} width="38rem" dismissable={phase !== 'running'}>
  {#if phase === 'loading'}
    <p class="text-ash" role="status">Looking for stack processes...</p>
  {:else if phase === 'failed'}
    <p class="text-ember" role="alert">{failure}</p>
  {:else if phase === 'running'}
    <p class="text-ash" role="status">Stopping processes and cleaning PATH...</p>
  {:else if phase === 'confirm' && preview}
    <div class="rounded-panel border border-ember/40 bg-ember-dim p-4" role="alert">
      <p class="font-semibold text-ember">This cannot be undone.</p>
      <p class="mt-1 text-bisque">
        {preview.targets.length} process{preview.targets.length === 1 ? '' : 'es'} will be killed without a graceful
        shutdown{preview.pathEntries.length ? `, and ${preview.pathEntries.length} PATH entr${preview.pathEntries.length === 1 ? 'y' : 'ies'} removed` : ''}.
        Unsaved database writes can be lost.
      </p>
    </div>
  {:else if phase === 'preview' && preview}
    {#if nothing}
      <p class="text-ash">Nothing under the stack root is running, and PATH has no stack entries.</p>
    {/if}
    {#if preview.targets.length}
      <h3 class="mb-1 text-lg">Will be killed</h3>
      <ul class="mb-4 divide-y divide-seam">
        {#each preview.targets as p, i (i)}{@render proc(p)}{/each}
      </ul>
    {/if}
    {#if preview.pathEntries.length}
      <h3 class="mb-1 text-lg">Removed from PATH</h3>
      <ul class="mb-4 space-y-0.5">
        {#each preview.pathEntries as e, i (i)}<li class="mono text-xs break-all text-ash select-text">{e}</li>{/each}
      </ul>
    {/if}
    {#if preview.skipped.length}
      <h3 class="mb-1 text-lg">Left alone</h3>
      <ul class="divide-y divide-seam">
        {#each preview.skipped as p, i (i)}{@render proc(p, 'not under root, left alone')}{/each}
      </ul>
    {/if}
  {:else if phase === 'report' && report}
    <p class="mb-3 text-celadon" role="status">
      Killed {report.killed.length} process{report.killed.length === 1 ? '' : 'es'}, removed {report.pathRemoved.length}
      PATH entr{report.pathRemoved.length === 1 ? 'y' : 'ies'}.
    </p>
    {#if report.failed.length}
      <h3 class="mb-1 text-lg text-ember">Could not kill</h3>
      <ul class="mb-4 divide-y divide-seam">
        {#each report.failed as f, i (i)}
          <li class="py-1">
            {label(f.process)} <span class="mono text-xs text-dust">PID {f.process.pid}</span>
            <span class="block text-xs text-ember">{f.error}</span>
          </li>
        {/each}
      </ul>
    {/if}
    {#if report.killed.length}
      <h3 class="mb-1 text-lg">Killed</h3>
      <ul class="mb-4 divide-y divide-seam">
        {#each report.killed as p, i (i)}{@render proc(p)}{/each}
      </ul>
    {/if}
    {#if report.skipped.length}
      <h3 class="mb-1 text-lg">Left alone</h3>
      <ul class="mb-4 divide-y divide-seam">
        {#each report.skipped as p, i (i)}{@render proc(p, 'not under root, left alone')}{/each}
      </ul>
    {/if}
    {#if report.pathRemoved.length}
      <h3 class="mb-1 text-lg">PATH entries removed</h3>
      <ul class="mb-2 space-y-0.5">
        {#each report.pathRemoved as e, i (i)}<li class="mono text-xs break-all text-ash select-text">{e}</li>{/each}
      </ul>
    {/if}
    {#if report.pathBackup}
      <p class="text-xs text-dust">PATH backup: <span class="mono select-text">{report.pathBackup}</span></p>
    {/if}
  {/if}

  {#snippet footer()}
    {#if phase === 'preview' && preview}
      <Button onclick={close}>Cancel</Button>
      <Button variant="danger" icon="flame" disabled={nothing} onclick={() => (phase = 'confirm')}>
        Review nuke
      </Button>
    {:else if phase === 'confirm'}
      <Button onclick={() => (phase = 'preview')}>Back</Button>
      <Button variant="danger" icon="flame" onclick={confirm}>Nuke now</Button>
    {:else}
      <Button disabled={phase === 'running'} onclick={close}>Close</Button>
    {/if}
  {/snippet}
</Dialog>
