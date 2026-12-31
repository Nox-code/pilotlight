<script lang="ts">
  import { api, errorMessage } from '../api';
  import { bytes, pct } from '../format';
  import { monitor } from '../stores/monitor.svelte';
  import { services } from '../stores/services.svelte';
  import { stack } from '../stores/stack.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { ApacheIncludeStatus, Mode, ServiceInfo } from '../types';
  import Banner from './Banner.svelte';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';
  import PortBadge from './PortBadge.svelte';
  import ServiceLinks from './ServiceLinks.svelte';
  import Sparkline from './Sparkline.svelte';
  import StatusDot from './StatusDot.svelte';
  import StopOsServiceDialog from './StopOsServiceDialog.svelte';

  interface Props {
    info: ServiceInfo;
    mode: Mode | null;
    laragonRunning: boolean;
  }
  let { info, mode, laragonRunning }: Props = $props();

  const status = $derived(services.statusOf(info.name));
  const svcState = $derived(status?.state ?? 'stopped');
  const sample = $derived(monitor.sampleOf(info.name));
  const transitional = $derived(svcState === 'starting' || svcState === 'stopping');
  const running = $derived(svcState === 'running' || svcState === 'starting');
  const canStart = $derived(!running && !transitional && !laragonRunning && !info.error && !!info.bin);
  const cpuHistory = $derived(monitor.cpuOf(info.name));

  let stopTarget = $state<string | null>(null);
  let stopping = $state(false);
  let include = $state<ApacheIncludeStatus | null>(null);
  let includeAsk = $state(false);
  let includeBusy = $state(false);

  const wantsInclude = $derived(info.name === 'apache' && mode === 'standalone');

  $effect(() => {
    if (!wantsInclude) {
      include = null;
      return;
    }
    let stale = false;
    api.apacheIncludeStatus().then(
      (s) => {
        if (!stale) include = s;
      },
      () => {
        if (!stale) include = null; // backend unavailable or no config: just hide the banner
      },
    );
    return () => {
      stale = true;
    };
  });

  async function changeVersion(e: Event & { currentTarget: HTMLSelectElement }) {
    try {
      const r = await api.setServiceVersion(info.name, e.currentTarget.value);
      if (r.path) toasts.push('info', `${info.label}: ${r.path}. Open a new terminal to use it.`);
    } catch (err) {
      toasts.push('error', errorMessage(err));
    }
    await services.refresh();
  }

  async function addInclude() {
    includeBusy = true;
    try {
      include = await api.ensureApacheInclude();
      toasts.push('success', 'Include line added');
    } catch (e) {
      toasts.push('error', errorMessage(e));
    } finally {
      includeBusy = false;
      includeAsk = false;
    }
  }
</script>

<article class="flex flex-col gap-3 rounded-panel border border-line bg-card p-4" aria-label={info.label}>
  <header class="flex items-center gap-3">
    <StatusDot state={svcState} />
    <h2 class="text-lg">{info.label}</h2>
    <span class="text-sm text-muted">{svcState}</span>
    <div class="ml-auto">
      {#if info.versions.length > 1}
        <label class="sr-only" for="ver-{info.name}">{info.label} version</label>
        <select
          id="ver-{info.name}"
          class="mono h-control-sm max-w-52 rounded-ctl border border-line bg-card-hi px-2 text-sm text-fg disabled:opacity-40"
          disabled={svcState !== 'stopped' || stack.busy}
          title={svcState !== 'stopped' ? 'Stop the service to change version' : 'Version'}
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
    </div>
  </header>

  {#if info.error}
    <Banner tone="error" title="Manifest error"><span class="mono break-all">{info.error}</span></Banner>
  {/if}
  {#if status?.lastError}
    <p class="text-sm text-danger">{status.lastError}</p>
  {/if}

  {#if sample && sample.ports.length > 0}
    <div class="flex flex-col gap-1.5">
      {#each sample.ports as p, i (i)}
        <PortBadge status={p} busy={stopping} onstopservice={(s) => (stopTarget = s)} />
      {/each}
    </div>
  {:else if info.port !== null}
    <span class="mono text-sm text-muted">:{info.port}</span>
  {/if}

  {#if include && !include.included}
    <Banner tone="info" title="Pilotlight's Apache include is missing">
      <span class="mono break-all">{include.includePath}</span> is not included in the main config.
      {#snippet actions()}
        <Button size="sm" disabled={!include?.mainConfig || includeBusy} onclick={() => (includeAsk = true)}>Add Include line</Button>
      {/snippet}
    </Banner>
  {/if}

  <div class="flex items-center gap-4">
    <div class="flex flex-col gap-0.5 text-xs text-muted">
      <Sparkline
        values={cpuHistory}
        max={Math.max(10, ...cpuHistory)}
        width={110}
        height={26}
        label="{info.label} CPU history"
      />
      <span class="mono">CPU {sample ? pct(sample.cpu) : '-'}</span>
    </div>
    <div class="flex flex-col gap-0.5 text-xs text-muted">
      <Sparkline values={monitor.memOf(info.name)} width={110} height={26} label="{info.label} memory history" />
      <span class="mono">RAM {sample ? bytes(sample.memBytes) : '-'}</span>
    </div>
  </div>

  <div class="mt-auto flex items-center gap-2 pt-1">
    {#if running}
      <Button size="sm" icon="stop" disabled={svcState === 'stopping' || stack.busy} onclick={() => services.stop(info.name)}>
        Stop
      </Button>
      <Button size="sm" icon="restart" disabled={transitional || stack.busy} onclick={() => services.restart(info.name)}>
        Restart
      </Button>
    {:else}
      <Button
        size="sm"
        variant="primary"
        icon="play"
        disabled={!canStart || stack.busy}
        onclick={() => services.start(info.name)}
      >
        Start
      </Button>
    {/if}
    <div class="ml-auto"><ServiceLinks {info} showOpen={svcState === 'running' || svcState === 'external'} /></div>
  </div>
</article>

<StopOsServiceDialog target={stopTarget} label={info.label} bind:stopping onclose={() => (stopTarget = null)} />

<Dialog open={includeAsk} title="Add Include line" onclose={() => (includeAsk = false)}>
  <p>
    Pilotlight will add an <code>Include</code> line for <span class="mono break-all">{include?.includePath}</span> to
    <span class="mono break-all">{include?.mainConfig}</span>.
  </p>
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (includeAsk = false)}>Cancel</Button>
    <Button variant="primary" disabled={includeBusy || !include?.mainConfig} onclick={addInclude}>Add Include line</Button>
  {/snippet}
</Dialog>
