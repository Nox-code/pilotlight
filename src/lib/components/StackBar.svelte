<script lang="ts">
  import { onMount } from 'svelte';
  import { monitor } from '../stores/monitor.svelte';
  import { nav } from '../stores/nav.svelte';
  import { php } from '../stores/php.svelte';
  import { profiles } from '../stores/profiles.svelte';
  import { services } from '../stores/services.svelte';
  import { stack } from '../stores/stack.svelte';
  import type { ServiceInfo } from '../types';
  import Button from './Button.svelte';

  interface Props {
    /** Enabled services, in display order. */
    visible: ServiceInfo[];
    laragonRunning: boolean;
  }
  let { visible, laragonRunning }: Props = $props();

  const stateOf = (name: string) => services.statusOf(name)?.state ?? 'stopped';
  const runningCount = $derived(visible.filter((s) => stateOf(s.name) === 'running').length);
  // What "Start all" would actually start: stopped or crashed, and startable at all.
  const startable = $derived(
    visible.filter((s) => {
      const st = stateOf(s.name);
      return (st === 'stopped' || st === 'crashed') && !s.error && !!s.bin;
    }).length,
  );
  const anyActive = $derived(visible.some((s) => stateOf(s.name) !== 'stopped' && stateOf(s.name) !== 'crashed'));

  const conflicts = $derived(
    (monitor.latest?.services ?? []).flatMap((s) => s.ports).filter((p) => p.kind === 'conflict').length,
  );

  const phpLabel = $derived.by(() => {
    const st = php.state;
    if (!st?.selected) return null;
    const v = st.versions.find((x) => x.folder === st.selected);
    if (!v) return st.selected;
    const flavour = /-nts\b/i.test(v.folder) ? ' nts' : /-ts\b/i.test(v.folder) ? ' ts' : '';
    return v.version + flavour;
  });

  onMount(() => {
    php.init();
    if (php.state === null && !php.loading) void php.refresh();
  });

  // "active profile" follows a switch made anywhere (PHP page, Setup, Sites' web server)
  const stackKey = $derived(`${php.state?.selected}|${services.list.map((s) => `${s.name}=${s.enabled ? s.version : '-'}`).join(',')}`);
  $effect(() => {
    void stackKey;
    if (!profiles.switching) void profiles.refresh();
  });

  const startBlocked = $derived(laragonRunning || stack.busy);
</script>

<section class="flex flex-wrap items-center gap-x-6 gap-y-3 rounded-panel border border-line bg-card px-4 py-3" aria-label="Stack">
  <div class="flex items-center gap-2 text-sm">
    <span class="text-muted">Services</span>
    <span><strong class="font-semibold text-fg">{runningCount}</strong> <span class="text-muted">of {visible.length} running</span></span>
  </div>

  <div class="flex items-center gap-2 text-sm">
    <span class="text-muted">PHP</span>
    <code class="text-fg">{phpLabel ?? '-'}</code>
    <Button size="sm" variant="ghost" disabled={php.switching} onclick={() => nav.go('php')}>Switch</Button>
  </div>

  <div class="flex items-center gap-2 text-sm">
    <span class="text-muted">Profile</span>
    {#if profiles.switching}
      <span class="text-accent">switching to {profiles.switching}...</span>
    {:else}
      <span class={profiles.active ? 'text-fg' : 'text-muted'}>{profiles.active ?? (profiles.state?.profiles.length ? 'custom' : 'none')}</span>
    {/if}
    <Button size="sm" variant="ghost" onclick={() => profiles.open()}>{profiles.state?.profiles.length ? 'Switch' : 'Save'}</Button>
  </div>

  {#if conflicts > 0}
    <button
      type="button"
      class="inline-flex items-center gap-1.5 rounded-ctl border border-danger/40 bg-danger-dim px-2 py-0.5 text-sm text-danger hover:border-danger"
      title="Show in Monitor"
      onclick={() => nav.go('monitor')}
    >
      Ports: {conflicts} conflict{conflicts === 1 ? '' : 's'}
    </button>
  {:else}
    <span class="text-sm text-muted">Ports: all clear</span>
  {/if}

  <div class="ml-auto flex items-center gap-2">
    {#if startable > 0}
      <Button variant="primary" icon="play" disabled={startBlocked} onclick={() => services.startAll()}>
        Start {startable} stopped
      </Button>
      <Button icon="restart" disabled={startBlocked || !anyActive} onclick={() => services.restartAll()}>Restart all</Button>
    {:else}
      <Button variant="primary" icon="restart" disabled={startBlocked || !anyActive} onclick={() => services.restartAll()}>
        Restart all
      </Button>
    {/if}
    <Button icon="stop" disabled={stack.busy || !anyActive} onclick={() => services.stopAll()}>Stop all</Button>
    <span class="mx-1 h-6 w-px bg-line" aria-hidden="true"></span>
    <button
      type="button"
      class="h-control-md rounded-ctl px-2 text-base text-danger hover:bg-danger-dim disabled:pointer-events-none disabled:opacity-40"
      disabled={stack.busy && !nav.nukeRunning}
      onclick={() => (nav.nukeOpen = true)}
    >
      Nuke...
    </button>
  </div>
</section>
