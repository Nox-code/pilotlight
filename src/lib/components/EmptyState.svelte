<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon, { type IconName } from './Icon.svelte';

  interface Props {
    icon: IconName;
    title: string;
    children?: Snippet;
  }
  let { icon, title, children }: Props = $props();
</script>

<div
  class="flex min-h-72 flex-col items-center justify-center gap-3 rounded-panel border border-dashed border-line bg-sidebar/60 px-8 py-12 text-center"
>
  <span class="flex size-11 items-center justify-center rounded-full bg-card-hi text-accent">
    <Icon name={icon} size={20} />
  </span>
  <h2 class="text-lg">{title}</h2>
  <div class="max-w-md text-balance text-muted">{@render children?.()}</div>
</div>
