<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage, isBusyError } from '../api';
  import { services } from '../stores/services.svelte';
  import { stack } from '../stores/stack.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { PhpPoolState } from '../types';
  import Button from './Button.svelte';

  let pool = $state<PhpPoolState | null>(null);
  let processes = $state(4);
  let maxRequests = $state(0);
  let saving = $state(false);

  const running = $derived(services.statusOf('php-fcgi')?.state === 'running');
  const changed = $derived(pool !== null && (processes !== pool.processes || maxRequests !== pool.maxRequests));
  const valid = $derived(
    pool !== null &&
      Number.isInteger(processes) &&
      processes >= pool.minProcesses &&
      processes <= pool.maxProcesses &&
      Number.isInteger(maxRequests) &&
      maxRequests >= 0,
  );

  onMount(() => {
    void load();
  });

  async function load() {
    try {
      pool = await api.phpPoolState();
      processes = pool.processes;
      maxRequests = pool.maxRequests;
    } catch (e) {
      toasts.push('error', `PHP processes: ${errorMessage(e)}`);
    }
  }

  async function apply() {
    saving = true;
    try {
      const wasRunning = running;
      pool = await api.setPhpPool(processes, maxRequests);
      toasts.push('success', wasRunning ? 'PHP processes updated; PHP and Nginx restarted.' : 'PHP processes updated.');
    } catch (e) {
      toasts.push(isBusyError(e) ? 'info' : 'error', `PHP processes: ${isBusyError(e) ? 'another operation is running' : errorMessage(e)}`);
    } finally {
      saving = false;
    }
  }

  function portList(ports: number[]): string {
    if (ports.length === 0) return 'none';
    return ports.join(', ');
  }
</script>

<section aria-labelledby="php-pool">
  <h2 id="php-pool" class="mb-1 text-lg">PHP processes for Nginx</h2>
  <p class="mb-3 max-w-[68ch] text-muted">
    php-cgi handles one request at a time, so with Nginx Pilotlight runs several of them for each PHP version a site uses and
    spreads requests across them.
    {#if pool && !pool.nginx}Apache runs PHP itself, so this applies once the Sites page is set to Nginx.{/if}
  </p>
  {#if pool}
    <div class="flex flex-col gap-4 rounded-panel border border-line bg-card p-4">
      <div class="flex flex-wrap items-end gap-4">
        <label class="flex flex-col gap-1 text-sm">
          <span class="text-muted">Processes per PHP version</span>
          <input
            type="number"
            min={pool.minProcesses}
            max={pool.maxProcesses}
            class="mono h-control-md w-28 rounded-ctl border border-line bg-card-hi px-2 text-fg"
            bind:value={processes}
          />
        </label>
        <label class="flex flex-col gap-1 text-sm">
          <span class="text-muted">Requests before a process is replaced</span>
          <input type="number" min="0" class="mono h-control-md w-36 rounded-ctl border border-line bg-card-hi px-2 text-fg" bind:value={maxRequests} />
        </label>
        <span class="flex-1"></span>
        <Button variant="primary" disabled={!changed || !valid || saving || stack.busy} onclick={apply}>
          {saving ? 'Applying...' : running ? 'Apply and restart PHP' : 'Apply'}
        </Button>
      </div>
      <p class="text-sm text-faint">
        {maxRequests === 0
          ? 'Processes are never replaced on a count. Set a number (1000, say) if memory grows over a long session.'
          : `Each process exits after about ${maxRequests} requests (the counts are staggered so they never all go at once) and Pilotlight starts a fresh one.`}
        Port {pool.xdebugPort} is always left free for Xdebug.
      </p>
      {#if !valid}
        <p class="text-sm text-danger" role="alert">Use {pool.minProcesses} to {pool.maxProcesses} processes and 0 or more requests.</p>
      {/if}

      <dl class="grid grid-cols-[minmax(10rem,auto)_1fr] gap-x-4 gap-y-1.5 border-t border-line pt-3 text-sm">
        {#each pool.groups as g (g.upstream)}
          <dt class="mono truncate" title={g.folder}>{g.folder || 'no PHP'}</dt>
          <dd class="text-muted">
            {#if g.shared}
              same processes as the stack's PHP, for {g.sites.join(', ')}
            {:else}
              <span class="mono text-fg">{portList(g.ports)}</span>
              {g.main ? 'for every site that is not pinned' : `for ${g.sites.join(', ')}`}
            {/if}
          </dd>
        {/each}
      </dl>
    </div>
  {:else}
    <p class="text-muted" role="status">Reading PHP process settings...</p>
  {/if}
</section>
