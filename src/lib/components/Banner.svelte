<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon, { type IconName } from './Icon.svelte';

  interface Props {
    tone?: 'warn' | 'error' | 'info';
    icon?: IconName;
    title: string;
    children?: Snippet;
    actions?: Snippet;
  }
  let { tone = 'warn', icon = 'alert', title, children, actions }: Props = $props();

  const tones = {
    warn: 'border-accent/40 bg-accent-dim text-accent',
    error: 'border-danger/40 bg-danger-dim text-danger',
    info: 'border-info/40 bg-card text-info',
  } as const;
</script>

<div role="status" class="flex items-start gap-3 rounded-panel border px-4 py-3 {tones[tone]}">
  <Icon name={icon} size={18} class="mt-0.5 shrink-0" />
  <div class="min-w-0 flex-1">
    <p class="font-semibold">{title}</p>
    {#if children}<div class="mt-0.5 text-fg/80">{@render children()}</div>{/if}
  </div>
  {#if actions}<div class="flex shrink-0 items-center gap-2">{@render actions()}</div>{/if}
</div>
