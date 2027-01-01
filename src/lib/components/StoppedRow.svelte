<script lang="ts">
  import { api, errorMessage } from '../api';
  import { monitor } from '../stores/monitor.svelte';
  import { services } from '../stores/services.svelte';
  import { stack } from '../stores/stack.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { ServiceInfo } from '../types';
  import Button from './Button.svelte';
  import PortBadge from './PortBadge.svelte';
  import ServiceLinks from './ServiceLinks.svelte';
  import StatusDot from './StatusDot.svelte';
  import StopOsServiceDialog from './StopOsServiceDialog.svelte';

  interface Props {
    info: ServiceInfo;
    laragonRunning: boolean;
  }
  let { info, laragonRunning }: Props = $props();

  const sample = $derived(monitor.sampleOf(info.name));
  const mainPort = $derived(sample?.ports.find((p) => p.port === info.port) ?? sample?.ports[0] ?? null);
  const conflicts = $derived(sample?.ports.filter((p) => p.kind === 'conflict') ?? []);
  const firstConflict = $derived(conflicts.find((p) => p.kind === 'conflict'));
  const canStart = $derived(!laragonRunning && !info.error && !!info.bin);

  let showOwner = $state(false);
  let stopTarget = $state<string | null>(null);
  let stopping = $state(false);

  async function changeVersion(e: Event & { currentTarget: HTMLSelectElement }) {
    try {
      const r = await api.setServiceVersion(info.name, e.currentTarget.value);
      if (r.path) toasts.push('info', `${info.label}: ${r.path}. Open a new terminal to use it.`);
    } catch (err) {
      toasts.push('error', errorMessage(err));
    }
    await services.refresh();
  }
</script>

<li class="flex flex-col gap-2 px-4 py-row">
  <div class="flex items-center gap-3">
    <StatusDot state="stopped" />
    <span class="w-28 shrink-0 font-medium">{info.label}</span>

    <span class="w-52 shrink-0">
      {#if info.versions.length > 1}
        <label class="sr-only" for="ver-{info.name}">{info.label} version</label>
        <select
          id="ver-{info.name}"
          class="mono h-control-sm max-w-52 rounded-ctl border border-line bg-card-hi px-2 text-sm text-fg disabled:opacity-40"
          disabled={stack.busy}
          value={info.version ?? ''}
          onchange={changeVersion}
        >
          {#each info.versions as v (v)}
            <option value={v}>{v}</option>
          {/each}
        </select>
      {:else if info.version}
        <span class="mono text-sm text-muted">{info.version}</span>
      {/if}
    </span>

    <span class="min-w-0 flex-1 truncate text-sm">
      {#if info.error}
        <span class="text-danger" title={info.error}>Manifest error</span>
      {:else if firstConflict}
        {const c = $derived(firstConflict)}
        {#if c.kind === 'conflict'}
          <span class="text-danger"><span class="mono">:{c.port}</span> in use by <span class="mono">{c.owner.name}</span></span>
          <button
            type="button"
            class="ml-2 text-muted underline-offset-2 hover:text-fg hover:underline"
            aria-expanded={showOwner}
            onclick={() => (showOwner = !showOwner)}
          >
            Who owns :{c.port}
          </button>
        {/if}
      {:else if mainPort}
        <span class="text-muted"><span class="mono">:{mainPort.port}</span> free</span>
      {:else if info.port !== null}
        <span class="mono text-muted">:{info.port}</span>
      {/if}
    </span>

    <ServiceLinks {info} showOpen={false} />
    <Button
      size="sm"
      variant="primary"
      icon="play"
      disabled={!canStart || stack.busy}
      title={laragonRunning ? 'Close Laragon first' : undefined}
      onclick={() => services.start(info.name)}
    >
      Start
    </Button>
  </div>

  {#if showOwner && conflicts.length > 0}
    <div class="flex flex-col gap-1.5 pl-6">
      {#each conflicts as p, i (i)}
        <PortBadge status={p} busy={stopping} onstopservice={(s) => (stopTarget = s)} />
      {/each}
    </div>
  {/if}
</li>

<StopOsServiceDialog target={stopTarget} label={info.label} bind:stopping onclose={() => (stopTarget = null)} />
