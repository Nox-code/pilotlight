<script lang="ts">
  import { onMount } from 'svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import Sparkline from '../lib/components/Sparkline.svelte';
  import StatusDot from '../lib/components/StatusDot.svelte';
  import { bytes, pct, uptime } from '../lib/format';
  import { monitor } from '../lib/stores/monitor.svelte';
  import { services } from '../lib/stores/services.svelte';
  import type { PortStatus } from '../lib/types';

  let expanded = $state<Record<string, boolean>>({});
  const tick = $derived(monitor.latest);

  onMount(() => {
    void monitor.init(); // app-lifetime listener, intentionally not torn down so history persists
  });

  function labelOf(name: string): string {
    return services.list.find((s) => s.name === name)?.label ?? name;
  }
  function portText(p: PortStatus): string {
    if (p.kind === 'free') return `:${p.port} free`;
    if (p.kind === 'ours') return `:${p.port} ours`;
    return `:${p.port} ${p.owner.name}${p.owner.service ? ` (${p.owner.service})` : ''}`;
  }
  function portTone(p: PortStatus): string {
    return p.kind === 'conflict' ? 'text-ember' : p.kind === 'ours' ? 'text-celadon' : 'text-ash';
  }
</script>

{#if !tick}
  <EmptyState icon="monitor" title="Waiting for the first sample">
    CPU, memory and port ownership for every service, updated every second.
  </EmptyState>
{:else}
  <div class="flex flex-col gap-4">
    <p class="text-sm text-ash">
      Total <span class="mono text-bisque">{pct(tick.totalCpu)}</span> CPU,
      <span class="mono text-bisque">{bytes(tick.totalMemBytes)}</span> RAM across
      <span class="mono text-bisque">{tick.cpuCount}</span> cores.
    </p>
    <div class="overflow-x-auto rounded-panel border border-seam bg-clay">
      <table class="w-full border-collapse text-left">
        <caption class="sr-only">Live service resource usage</caption>
        <thead class="border-b border-seam text-sm text-ash">
          <tr>
            <th scope="col" class="px-4 py-2.5 font-medium">Service</th>
            <th scope="col" class="px-4 py-2.5 font-medium">State</th>
            <th scope="col" class="px-4 py-2.5 font-medium">PIDs</th>
            <th scope="col" class="px-4 py-2.5 font-medium">CPU</th>
            <th scope="col" class="px-4 py-2.5 font-medium">RAM</th>
            <th scope="col" class="px-4 py-2.5 font-medium">Ports</th>
            <th scope="col" class="px-4 py-2.5 font-medium">Uptime</th>
          </tr>
        </thead>
        <tbody>
          {#each tick.services as s (s.name)}
            {@const root = s.pids[0]}
            {@const children = s.pids.slice(1)}
            {@const open = expanded[s.name] ?? false}
            {@const cpuHistory = monitor.cpuOf(s.name)}
            <tr class="border-b border-seam/60 align-top last:border-0">
              <th scope="row" class="px-4 py-3 font-medium">{labelOf(s.name)}</th>
              <td class="px-4 py-3">
                <span class="inline-flex items-center gap-2"><StatusDot state={s.state} />{s.state}</span>
              </td>
              <td class="px-4 py-3">
                {#if root === undefined}
                  <span class="text-dust">-</span>
                {:else}
                  <div class="mono">{root}</div>
                  {#if children.length > 0}
                    <button
                      type="button"
                      class="mt-0.5 inline-flex items-center gap-1 text-sm text-ash hover:text-bisque"
                      aria-expanded={open}
                      aria-label="{open ? 'Hide' : 'Show'} {children.length} child processes of {labelOf(s.name)}"
                      onclick={() => (expanded[s.name] = !open)}
                    >
                      <Icon name="chevron" size={12} class={open ? 'rotate-90' : ''} />
                      +{children.length} children
                    </button>
                    {#if open}
                      <ul class="mono mt-1 text-sm text-ash">
                        {#each children as pid (pid)}<li>{pid}</li>{/each}
                      </ul>
                    {/if}
                  {/if}
                {/if}
              </td>
              <td class="px-4 py-3">
                <div class="mono">{pct(s.cpu)}</div>
                <Sparkline
                  values={cpuHistory}
                  max={Math.max(10, ...cpuHistory)}
                  width={96}
                  height={24}
                  label="{labelOf(s.name)} CPU history"
                />
              </td>
              <td class="px-4 py-3">
                <div class="mono">{bytes(s.memBytes)}</div>
                <Sparkline values={monitor.memOf(s.name)} width={96} height={24} label="{labelOf(s.name)} memory history" />
              </td>
              <td class="px-4 py-3">
                {#if s.ports.length === 0}
                  <span class="text-dust">-</span>
                {:else}
                  <ul class="mono text-sm">
                    {#each s.ports as p, i (i)}<li class={portTone(p)}>{portText(p)}</li>{/each}
                  </ul>
                {/if}
              </td>
              <td class="mono px-4 py-3">{uptime(s.uptimeSecs)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  </div>
{/if}
