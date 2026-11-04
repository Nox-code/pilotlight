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
      ? 'border-seam text-ash'
      : status.kind === 'ours'
        ? 'border-celadon/40 bg-celadon-dim text-celadon'
        : 'border-ember/40 bg-ember-dim text-ember',
  );
  const word = $derived(status.kind === 'free' ? 'free' : status.kind === 'ours' ? 'in use by Kiln' : 'conflict');
</script>

<div class="flex flex-wrap items-center gap-2">
  <span class="inline-flex items-center gap-1.5 rounded-ctl border px-2 py-0.5 text-sm {tone}">
    <span class="mono">:{status.port}</span>
    <span>{word}</span>
  </span>
  {#if status.kind === 'conflict'}
    {@const o = status.owner}
    <span class="text-sm text-ash">
      <span class="mono">{o.name}</span> (PID <span class="mono">{o.pid}</span>){#if o.service}, Windows service
        <span class="mono">{o.service}</span>{/if}
    </span>
    {#if o.service}
      {@const svc = o.service}
      <Button size="sm" variant="danger" icon="stop" disabled={busy} onclick={() => onstopservice?.(svc)}>
        Stop service {svc}
      </Button>
    {/if}
  {/if}
</div>
