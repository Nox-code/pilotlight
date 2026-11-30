<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../lib/api';
  import Banner from '../lib/components/Banner.svelte';
  import Checklist from '../lib/components/Checklist.svelte';
  import { checklist } from '../lib/help/checklist.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import StoppedRow from '../lib/components/StoppedRow.svelte';
  import StackBar from '../lib/components/StackBar.svelte';
  import ServiceCard from '../lib/components/ServiceCard.svelte';
  import { monitor } from '../lib/stores/monitor.svelte';
  import { services } from '../lib/stores/services.svelte';
  import type { Mode } from '../lib/types';

  let mode = $state<Mode | null>(null);
  const laragonRunning = $derived(monitor.latest?.laragonRunning ?? false);
  const visible = $derived([...services.list.filter((s) => s.enabled)].sort((a, b) => a.order - b.order));
  // Plain "stopped" goes in the compact list; crashed keeps a full card for its lastError.
  const isStopped = (name: string) => (services.statusOf(name)?.state ?? 'stopped') === 'stopped';
  const active = $derived(visible.filter((s) => !isStopped(s.name)));
  const stopped = $derived(visible.filter((s) => isStopped(s.name)));

  onMount(() => {
    void monitor.init(); // app-lifetime listener, intentionally not torn down so history persists
    api.getConfig().then(
      (c) => (mode = c.mode),
      () => {}, // backend not available: keep default
    );
  });
</script>

<div class="flex flex-col gap-4">
  {#if !checklist.dismissed && !checklist.complete}
    <Checklist dismissible />
  {/if}

  {#if laragonRunning}
    <Banner tone="warn" title="Laragon is running">
      Close Laragon before starting services from Pilotlight, so the two don't fight over the same ports.
    </Banner>
  {/if}

  {#if services.loaded && visible.length > 0}
    <StackBar {visible} {laragonRunning} />
  {/if}

  {#if !services.loaded}
    <p class="text-muted" aria-live="polite">Loading services...</p>
  {:else if visible.length === 0}
    <EmptyState icon="dashboard" title="No services found">
      Choose a root folder in Settings and Pilotlight will list the services it finds.
    </EmptyState>
  {:else}
    {#if active.length > 0}
      <div class="grid grid-cols-[repeat(auto-fill,minmax(22rem,1fr))] gap-4">
        {#each active as info (info.name)}
          <ServiceCard {info} {mode} {laragonRunning} />
        {/each}
      </div>
    {/if}
    {#if stopped.length > 0}
      <section aria-labelledby="stopped-h" class="flex flex-col gap-2">
        <h2 id="stopped-h" class="text-base text-muted">Stopped</h2>
        <ul class="divide-y divide-line rounded-panel border border-line bg-card">
          {#each stopped as info (info.name)}
            <StoppedRow {info} {laragonRunning} />
          {/each}
        </ul>
      </section>
    {/if}
  {/if}
</div>
