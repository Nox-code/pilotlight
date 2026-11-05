<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../lib/api';
  import Banner from '../lib/components/Banner.svelte';
  import Button from '../lib/components/Button.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import ServiceCard from '../lib/components/ServiceCard.svelte';
  import { monitor } from '../lib/stores/monitor.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { stack } from '../lib/stores/stack.svelte';
  import type { Mode } from '../lib/types';

  let mode = $state<Mode | null>(null);
  const laragonRunning = $derived(monitor.latest?.laragonRunning ?? false);
  const visible = $derived([...services.list.filter((s) => s.enabled)].sort((a, b) => a.order - b.order));

  onMount(() => {
    void monitor.init(); // app-lifetime listener, intentionally not torn down so history persists
    api.getConfig().then(
      (c) => (mode = c.mode),
      () => {}, // backend not available: keep default
    );
  });
</script>

<div class="flex flex-col gap-4">
  {#if laragonRunning}
    <Banner tone="warn" title="Laragon is running">
      Close Laragon before starting services from Kiln, so the two don't fight over the same ports.
    </Banner>
  {/if}

  <div class="flex items-center gap-2">
    <Button variant="primary" icon="play" disabled={laragonRunning || stack.busy} onclick={() => services.startAll()}>
      Start all
    </Button>
    <Button icon="stop" disabled={stack.busy} onclick={() => services.stopAll()}>Stop all</Button>
    <Button icon="restart" disabled={laragonRunning || stack.busy} onclick={() => services.restartAll()}>
      Restart all
    </Button>
  </div>

  {#if !services.loaded}
    <p class="text-muted" aria-live="polite">Loading services...</p>
  {:else if visible.length === 0}
    <EmptyState icon="dashboard" title="No services found">
      Choose a root folder in Settings and Kiln will list the services it finds.
    </EmptyState>
  {:else}
    <div class="grid grid-cols-[repeat(auto-fill,minmax(22rem,1fr))] gap-4">
      {#each visible as info (info.name)}
        <ServiceCard {info} {mode} {laragonRunning} />
      {/each}
    </div>
  {/if}
</div>
