<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import Icon, { type IconName } from './Icon.svelte';

  interface Props extends Omit<HTMLButtonAttributes, 'children'> {
    variant?: 'primary' | 'secondary' | 'ghost' | 'danger';
    size?: 'sm' | 'md';
    icon?: IconName;
    children?: Snippet;
  }
  let { variant = 'secondary', size = 'md', icon, children, class: klass = '', type = 'button', ...rest }: Props = $props();

  const variants = {
    primary: 'bg-accent text-surface enabled:hover:brightness-110 font-semibold',
    secondary: 'bg-card-hi text-fg border border-line enabled:hover:border-faint',
    ghost: 'text-muted enabled:hover:text-fg enabled:hover:bg-card-hi',
    danger: 'bg-danger-dim text-danger border border-danger/40 enabled:hover:bg-danger enabled:hover:text-surface',
  } as const;
  const sizes = { sm: 'h-control-sm px-2.5 text-sm gap-1.5', md: 'h-control-md px-3.5 text-base gap-2' } as const;
</script>

<button
  {type}
  class="inline-flex shrink-0 items-center justify-center rounded-ctl whitespace-nowrap transition-colors duration-150 disabled:opacity-40 {variants[
    variant
  ]} {sizes[size]} {klass}"
  {...rest}
>
  {#if icon}<Icon name={icon} size={size === 'sm' ? 14 : 16} />{/if}
  {@render children?.()}
</button>
