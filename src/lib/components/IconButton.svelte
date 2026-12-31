<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import Icon, { type IconName } from './Icon.svelte';

  interface Props extends Omit<HTMLButtonAttributes, 'children'> {
    icon: IconName;
    /** Accessible name; also the tooltip unless `title` is given. */
    label: string;
    title?: string;
    active?: boolean;
    size?: 'sm' | 'md';
    iconSize?: number;
    children?: Snippet;
  }
  let { icon, label, title, active = false, size = 'md', iconSize = 17, children, class: klass = '', type = 'button', ...rest }: Props = $props();
</script>

<button
  {type}
  title={title ?? label}
  aria-label={label}
  class="relative inline-flex aspect-square shrink-0 items-center justify-center rounded-ctl text-muted transition-colors duration-150 enabled:hover:bg-card-hi enabled:hover:text-fg disabled:opacity-40 {size ===
  'sm'
    ? 'h-control-sm'
    : 'h-control-md'} {active
    ? 'bg-card-hi text-fg'
    : ''} {klass}"
  {...rest}
>
  <Icon name={icon} size={iconSize} />
  {@render children?.()}
</button>
