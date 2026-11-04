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
    primary: 'bg-amber text-soot hover:brightness-110 font-semibold',
    secondary: 'bg-clay-hi text-bisque border border-seam hover:border-dust',
    ghost: 'text-ash hover:text-bisque hover:bg-clay-hi',
    danger: 'bg-ember-dim text-ember border border-ember/40 hover:bg-ember hover:text-soot',
  } as const;
  const sizes = { sm: 'h-7 px-2.5 text-sm gap-1.5', md: 'h-9 px-3.5 text-base gap-2' } as const;
</script>

<button
  {type}
  class="inline-flex shrink-0 items-center justify-center rounded-ctl whitespace-nowrap transition-colors duration-150 disabled:pointer-events-none disabled:opacity-40 {variants[
    variant
  ]} {sizes[size]} {klass}"
  {...rest}
>
  {#if icon}<Icon name={icon} size={size === 'sm' ? 14 : 16} />{/if}
  {@render children?.()}
</button>
