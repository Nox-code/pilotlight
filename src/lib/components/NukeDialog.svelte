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
  /** Opt-in: also strip stack entries from the user PATH (off each time the dialog opens). */
  let cleanPath = $state(false);

  $effect(() => {
    if (!nav.nukeOpen) return;
    // Reopened while a nuke is still running: keep showing it, never restart the preview.
    if (untrack(() => phase) === 'running') return;
    phase = 'loading';
    preview = null;
    report = null;
    cleanPath = false;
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

  function plural(n: number, one: string, many: string): string {
    return `${n} ${n === 1 ? one : many}`;
  }

  /** "Stopped Apache and Mailpit, killed 1 leftover process." */
  function nukeSummary(r: NukeReport): string {
    const parts: string[] = [];
    if (r.stopped.length) {
      const names = r.stopped.map((n) => services.list.find((s) => s.name === n)?.label ?? n);
      const list = names.length > 1 ? `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}` : names[0];
      parts.push(`stopped ${list}`);
    }
    if (r.killed.length) parts.push(`killed ${plural(r.killed.length, 'leftover process', 'leftover processes')}`);
    if (r.pathRemoved.length) parts.push(`removed ${plural(r.pathRemoved.length, 'PATH entry', 'PATH entries')}`);
    if (!parts.length) return 'Nothing was running; the stack is clean.';
    const text = parts.join(', ');
    return text.charAt(0).toUpperCase() + text.slice(1) + '.';
  }

  const pathCount = $derived(cleanPath && preview ? preview.pathEntries.length : 0);
  const nothing = $derived(preview !== null && preview.targets.length === 0 && pathCount === 0);

  async function confirm() {
    phase = 'running';
    nav.nukeRunning = true;
    try {
      report = await api.nuke(cleanPath);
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
      <span class="mono text-xs text-faint">PID {p.pid}</span>
      {#if p.exe}<span class="mono block truncate text-xs text-faint">{p.exe}</span>{/if}
    </span>
    {#if note}<span class="shrink-0 text-xs text-muted">{note}</span>{/if}
  </li>
{/snippet}

<Dialog open={nav.nukeOpen} title="Nuke the stack" onclose={close} width="38rem" dismissable={phase !== 'running'}>
  {#if phase === 'loading'}
    <p class="text-muted" role="status">Looking for stack processes...</p>
  {:else if phase === 'failed'}
    <p class="text-danger" role="alert">{failure}</p>
  {:else if phase === 'running'}
    <p class="text-muted" role="status">Stopping processes{cleanPath ? ' and cleaning PATH' : ''}...</p>
  {:else if phase === 'confirm' && preview}
    <div class="rounded-panel border border-danger/40 bg-danger-dim p-4" role="alert">
      <p class="font-semibold text-danger">This cannot be undone.</p>
      <p class="mt-1 text-fg">
        {preview.targets.length} process{preview.targets.length === 1 ? '' : 'es'} will be killed without a graceful
        shutdown{pathCount ? `, and ${pathCount} PATH entr${pathCount === 1 ? 'y' : 'ies'} removed` : ''}.
        Unsaved database writes can be lost.
      </p>
    </div>
  {:else if phase === 'preview' && preview}
    {#if nothing}
      <p class="text-muted">Nothing under the stack root is running{cleanPath ? ', and PATH has no stack entries' : ''}.</p>
    {/if}
    {#if preview.targets.length}
      <h3 class="mb-1 text-lg">Will be killed</h3>
      <ul class="mb-4 divide-y divide-line">
        {#each preview.targets as p, i (i)}{@render proc(p)}{/each}
      </ul>
    {/if}
    {#if preview.pathEntries.length}
      <label class="mb-2 flex items-center gap-2">
        <input type="checkbox" class="size-4 accent-danger" bind:checked={cleanPath} />
        Also remove stack entries from my PATH
      </label>
      {#if cleanPath}
        <ul class="mb-4 space-y-0.5">
          {#each preview.pathEntries as e, i (i)}<li class="mono text-xs break-all text-muted select-text">{e}</li>{/each}
        </ul>
      {:else}
        <p class="mb-4 text-xs text-faint">PATH is left as is, so php and friends keep working in new terminals.</p>
      {/if}
    {/if}
    {#if preview.skipped.length}
      <h3 class="mb-1 text-lg">Left alone</h3>
      <ul class="divide-y divide-line">
        {#each preview.skipped as p, i (i)}{@render proc(p, 'not under root, left alone')}{/each}
      </ul>
    {/if}
  {:else if phase === 'report' && report}
    <p class="mb-3 text-ok" role="status">
      {nukeSummary(report)}
    </p>
    {#if report.failed.length}
      <h3 class="mb-1 text-lg text-danger">Could not kill</h3>
      <ul class="mb-4 divide-y divide-line">
        {#each report.failed as f, i (i)}
          <li class="py-1">
            {label(f.process)} <span class="mono text-xs text-faint">PID {f.process.pid}</span>
            <span class="block text-xs text-danger">{f.error}</span>
          </li>
        {/each}
      </ul>
    {/if}
    {#if report.killed.length}
      <h3 class="mb-1 text-lg">Killed</h3>
      <ul class="mb-4 divide-y divide-line">
        {#each report.killed as p, i (i)}{@render proc(p)}{/each}
      </ul>
    {/if}
    {#if report.skipped.length}
      <h3 class="mb-1 text-lg">Left alone</h3>
      <ul class="mb-4 divide-y divide-line">
        {#each report.skipped as p, i (i)}{@render proc(p, 'not under root, left alone')}{/each}
      </ul>
    {/if}
    {#if report.pathRemoved.length}
      <h3 class="mb-1 text-lg">PATH entries removed</h3>
      <ul class="mb-2 space-y-0.5">
        {#each report.pathRemoved as e, i (i)}<li class="mono text-xs break-all text-muted select-text">{e}</li>{/each}
      </ul>
    {/if}
    {#if report.pathBackup}
      <p class="text-xs text-faint">PATH backup: <span class="mono select-text">{report.pathBackup}</span></p>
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
