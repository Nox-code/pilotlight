<script lang="ts">
  import type { PortStatus } from '../types';
  import Button from './Button.svelte';

  interface Props {
    status: PortStatus;
    onstopservice?: (service: string) => void;
    busy?: boolean;
  }
  let { status, onstopservice, busy = false }: Props = $props();

  const tone = $derived(
    status.kind === 'free'
      ? 'border-line text-muted'
      : status.kind === 'ours'
        ? 'border-ok/40 bg-ok-dim text-ok'
        : 'border-danger/40 bg-danger-dim text-danger',
  );
  const word = $derived(status.kind === 'free' ? 'free' : status.kind === 'ours' ? 'in use by Pilotlight' : 'conflict');
</script>

<div class="flex flex-wrap items-center gap-2">
  <span class="inline-flex items-center gap-1.5 rounded-ctl border px-2 py-0.5 text-sm {tone}">
    <span class="mono">:{status.port}</span>
    <span>{word}</span>
  </span>
  {#if status.kind === 'conflict'}
    {const o = $derived(status.owner)}
    <span class="text-sm text-muted">
      <span class="mono">{o.name}</span> (PID <span class="mono">{o.pid}</span>){#if o.service}, Windows service
        <span class="mono">{o.service}</span>{/if}
    </span>
    {#if o.service}
      {const svc = $derived(o.service)}
      <Button size="sm" variant="danger" icon="stop" disabled={busy} onclick={() => onstopservice?.(svc)}>
        Stop service {svc}
      </Button>
    {/if}
  {/if}
</div>
