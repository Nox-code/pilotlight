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
    iconSize?: number;
    children?: Snippet;
  }
  let { icon, label, title, active = false, iconSize = 17, children, class: klass = '', type = 'button', ...rest }: Props = $props();
</script>

<button
  {type}
  title={title ?? label}
  aria-label={label}
  class="relative inline-flex size-control-md shrink-0 items-center justify-center rounded-ctl text-muted transition-colors duration-150 hover:bg-card-hi hover:text-fg disabled:pointer-events-none disabled:opacity-40 {active
    ? 'bg-card-hi text-fg'
    : ''} {klass}"
  {...rest}
>
  <Icon name={icon} size={iconSize} />
  {@render children?.()}
</button>
