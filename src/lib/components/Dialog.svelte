<script lang="ts">
  import type { Snippet } from 'svelte';
  import IconButton from './IconButton.svelte';

  interface Props {
    open: boolean;
    title: string;
    onclose: () => void;
    children: Snippet;
    footer?: Snippet;
    width?: string;
    /** When false the dialog re-opens if the browser closes it natively (e.g. repeated Esc). */
    dismissable?: boolean;
  }
  let { open, title, onclose, children, footer, width = '32rem', dismissable = true }: Props = $props();

  let el = $state<HTMLDialogElement>();

  // Native modal <dialog> provides the focus trap, Esc handling and inert background.
  $effect(() => {
    if (!el) return;
    if (open && !el.open) el.showModal();
    else if (!open && el.open) el.close();
  });

  // Chromium can close a modal dialog on repeated Esc even though cancel was prevented.
  function onNativeClose() {
    if (!open) return;
    if (dismissable) onclose();
    else if (el && !el.open) el.showModal();
  }

  function onBackdrop(e: MouseEvent) {
    if (e.target === el) onclose();
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<dialog
  bind:this={el}
  oncancel={(e) => {
    e.preventDefault();
    onclose();
  }}
  onclose={onNativeClose}
  onclick={onBackdrop}
  aria-label={title}
  class="m-auto max-h-[85vh] max-w-[92vw] overflow-hidden rounded-panel border border-line bg-card p-0 text-fg shadow-2xl backdrop:bg-overlay/70 open:animate-pop"
  style:width
>
  {#if open}
    <div class="flex max-h-[85vh] flex-col">
      <header class="flex items-center justify-between border-b border-line px-5 py-3.5">
        <h2 class="text-lg">{title}</h2>
        <IconButton icon="x" label="Close" size="sm" iconSize={16} onclick={onclose} />
      </header>
      <div class="overflow-auto px-5 py-4">{@render children()}</div>
      {#if footer}
        <footer class="flex justify-end gap-2 border-t border-line px-5 py-3">{@render footer()}</footer>
      {/if}
    </div>
  {/if}
</dialog>
