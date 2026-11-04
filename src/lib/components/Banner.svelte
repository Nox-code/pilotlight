<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon from './Icon.svelte';

  interface Props {
    tone?: 'warn' | 'error' | 'info';
    title: string;
    children?: Snippet;
    actions?: Snippet;
  }
  let { tone = 'warn', title, children, actions }: Props = $props();

  const tones = {
    warn: 'border-amber/40 bg-amber-dim text-amber',
    error: 'border-ember/40 bg-ember-dim text-ember',
    info: 'border-slip/40 bg-clay text-slip',
  } as const;
</script>

<div role="status" class="flex items-start gap-3 rounded-panel border px-4 py-3 {tones[tone]}">
  <Icon name="alert" size={18} class="mt-0.5 shrink-0" />
  <div class="min-w-0 flex-1">
    <p class="font-semibold">{title}</p>
    {#if children}<div class="mt-0.5 text-bisque/80">{@render children()}</div>{/if}
  </div>
  {#if actions}<div class="flex shrink-0 items-center gap-2">{@render actions()}</div>{/if}
</div>
