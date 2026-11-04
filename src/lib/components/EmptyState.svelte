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
  class="flex min-h-72 flex-col items-center justify-center gap-3 rounded-panel border border-dashed border-seam bg-kiln/60 px-8 py-12 text-center"
>
  <span class="flex size-11 items-center justify-center rounded-full bg-clay-hi text-amber">
    <Icon name={icon} size={20} />
  </span>
  <h2 class="text-lg">{title}</h2>
  <div class="max-w-sm text-ash">{@render children?.()}</div>
</div>
