<script lang="ts">
  import { onMount } from 'svelte';
  import Button from '../lib/components/Button.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import Sparkline from '../lib/components/Sparkline.svelte';
  import StatusDot from '../lib/components/StatusDot.svelte';
  import { bytes, pct, uptime } from '../lib/format';
  import { splitSamples } from '../lib/monitorSplit';
  import { monitor } from '../lib/stores/monitor.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { stack } from '../lib/stores/stack.svelte';
  import type { PortStatus } from '../lib/types';

  let expanded = $state<Record<string, boolean>>({});
  const tick = $derived(monitor.latest);
  const split = $derived(splitSamples(tick?.services ?? []));

  onMount(() => {
    void monitor.init(); // app-lifetime listener, intentionally not torn down so history persists
  });

  function labelOf(name: string): string {
    return services.list.find((s) => s.name === name)?.label ?? name;
  }
  function enabledOf(name: string): boolean {
    return services.list.find((s) => s.name === name)?.enabled ?? true;
  }
  function portText(p: PortStatus): string {
    if (p.kind === 'free') return `:${p.port} free`;
    if (p.kind === 'ours') return `:${p.port} ours`;
    return `:${p.port} ${p.owner.name}${p.owner.service ? ` (${p.owner.service})` : ''}`;
  }
  function portTone(p: PortStatus): string {
    return p.kind === 'conflict' ? 'text-danger' : p.kind === 'ours' ? 'text-ok' : 'text-muted';
  }
</script>

{#if !tick}
  <EmptyState icon="monitor" title="Waiting for the first sample">
    CPU, memory and port ownership for every service, updated every second.
  </EmptyState>
{:else}
  <div class="flex flex-col gap-4">
    <p class="text-sm text-muted">
      Total <span class="mono text-fg">{pct(tick.totalCpu)}</span> CPU,
      <span class="mono text-fg">{bytes(tick.totalMemBytes)}</span> RAM across
      <span class="mono text-fg">{tick.cpuCount}</span> cores.
    </p>
    {#if split.active.length === 0}
      <div class="flex flex-col items-center gap-3 rounded-panel border border-dashed border-line bg-sidebar/60 px-8 py-8 text-center">
        <p class="text-muted">Nothing is running. Start the stack to see CPU, memory and ports here.</p>
        <Button variant="primary" icon="play" disabled={stack.busy} onclick={() => services.startAll()}>
          Start all
        </Button>
      </div>
    {:else}
      <div class="overflow-x-auto rounded-panel border border-line bg-card">
        <table class="w-full border-collapse text-left">
          <caption class="sr-only">Live service resource usage</caption>
          <thead class="border-b border-line text-sm text-muted">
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
            {#each split.active as s (s.name)}
              {const root = $derived(s.pids[0])}
              {const children = $derived(s.pids.slice(1))}
              {const open = $derived(expanded[s.name] ?? false)}
              {const cpuHistory = $derived(monitor.cpuOf(s.name))}
              <tr class="border-b border-line/60 align-top last:border-0">
                <th scope="row" class="px-4 py-3 font-medium">{labelOf(s.name)}</th>
                <td class="px-4 py-3">
                  <span class="inline-flex items-center gap-2"><StatusDot state={s.state} />{s.state}</span>
                </td>
                <td class="px-4 py-3">
                  {#if root === undefined}
                    <span class="text-faint">-</span>
                  {:else}
                    <div class="mono">{root}</div>
                    {#if children.length > 0}
                      <button
                        type="button"
                        class="mt-0.5 inline-flex items-center gap-1 text-sm text-muted hover:text-fg"
                        aria-expanded={open}
                        aria-label="{open ? 'Hide' : 'Show'} {children.length} child processes of {labelOf(s.name)}"
                        onclick={() => (expanded[s.name] = !open)}
                      >
                        <Icon name="chevron" size={12} class={open ? 'rotate-90' : ''} />
                        +{children.length} children
                      </button>
                      {#if open}
                        <ul class="mono mt-1 text-sm text-muted">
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
                    <span class="text-faint">-</span>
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
    {/if}

    {#if split.idle.length > 0}
      <section aria-labelledby="idle-h" class="flex flex-col gap-2">
        <h2 id="idle-h" class="text-base">
          <button
            type="button"
            class="inline-flex items-center gap-1.5 text-muted hover:text-fg"
            aria-expanded={monitor.showIdle}
            aria-controls="idle-list"
            onclick={() => (monitor.showIdle = !monitor.showIdle)}
          >
            <Icon name="chevron" size={12} class={monitor.showIdle ? 'rotate-90' : ''} />
            Not running ({split.idle.length})
          </button>
        </h2>
        {#if monitor.showIdle}
          <ul id="idle-list" class="divide-y divide-line rounded-panel border border-line bg-card">
            {#each split.idle as s (s.name)}
              <li class="flex items-center gap-3 px-4 py-2 text-sm">
                <StatusDot state={s.state} />
                <span class="w-36 shrink-0 font-medium">{labelOf(s.name)}</span>
                <span class="w-24 shrink-0 text-muted">{enabledOf(s.name) ? 'stopped' : 'disabled'}</span>
                {#if s.ports.length > 0}
                  <span class="mono flex flex-wrap gap-x-3">
                    {#each s.ports as p, i (i)}<span class={portTone(p)}>{portText(p)}</span>{/each}
                  </span>
                {/if}
              </li>
            {/each}
          </ul>
        {/if}
      </section>
    {/if}
  </div>
{/if}
