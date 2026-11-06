<script lang="ts" module>
  import type { IconName } from './Icon.svelte';

  /** One command in a "⋯" menu. */
  export interface MenuItem {
    label: string;
    icon?: IconName;
    danger?: boolean;
    onclick: () => void;
  }
</script>

<script lang="ts">
  import Icon from './Icon.svelte';

  /** A "⋯" button with a short menu of secondary commands. */
  interface Props {
    items: MenuItem[];
    label: string;
  }
  let { items, label }: Props = $props();

  let open = $state(false);
  let root = $state<HTMLDivElement>();
  let buttonEl = $state<HTMLButtonElement>();

  function pick(item: MenuItem) {
    open = false;
    buttonEl?.focus();
    item.onclick();
  }
  function onWindowClick(e: MouseEvent) {
    if (open && root && !root.contains(e.target as Node)) open = false;
  }
  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && open) {
      e.stopPropagation();
      open = false;
      buttonEl?.focus();
    }
  }
</script>

<svelte:window onclick={onWindowClick} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="relative" bind:this={root} onkeydown={onKeydown}>
  <button
    bind:this={buttonEl}
    type="button"
    class="flex size-9 items-center justify-center rounded-ctl border border-line text-muted transition-colors hover:border-faint hover:text-fg"
    aria-label={label}
    aria-haspopup="menu"
    aria-expanded={open}
    onclick={() => (open = !open)}
  >
    <Icon name="more" size={16} />
  </button>
  {#if open}
    <div role="menu" aria-label={label} class="absolute right-0 z-20 mt-1 flex min-w-48 flex-col gap-0.5 rounded-panel border border-line bg-card p-1 shadow-lg">
      {#each items as item (item.label)}
        <button
          type="button"
          role="menuitem"
          class="flex items-center gap-2 rounded-ctl px-2.5 py-1.5 text-left text-sm transition-colors hover:bg-card-hi {item.danger ? 'text-danger' : 'text-fg'}"
          onclick={() => pick(item)}
        >
          {#if item.icon}<Icon name={item.icon} size={14} />{:else}<span class="w-3.5"></span>{/if}
          {item.label}
        </button>
      {/each}
    </div>
  {/if}
</div>
