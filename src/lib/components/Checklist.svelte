<script lang="ts">
  /** The getting-started checklist as a card (Dashboard and Help). */
  import { onMount } from 'svelte';
  import { checklist } from '../help/checklist.svelte';
  import { runTry } from '../help/try';
  import { nav } from '../stores/nav.svelte';
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';

  /** Offer "Hide" (Dashboard); Help always shows it. */
  let { dismissible = false }: { dismissible?: boolean } = $props();

  onMount(() => void checklist.refresh());

  const items = $derived(checklist.items);
  const done = $derived(checklist.doneCount);
  const next = $derived(items.find((i) => !i.done)?.id);
</script>

<section class="rounded-panel border border-line bg-card p-5" aria-label="Getting started" data-checklist>
  <div class="flex items-start justify-between gap-4">
    <div>
      <h2 class="text-lg font-semibold">{checklist.complete ? 'You are all set' : 'Get set up'}</h2>
      <p class="mt-0.5 text-sm text-muted">
        {checklist.complete ? 'Everything on the list is done. The guides cover the rest.' : `${done} of ${items.length} done. Each step ticks itself off when it's done.`}
      </p>
    </div>
    <div class="flex shrink-0 items-center gap-1">
      <Button size="sm" variant="ghost" icon="checkup" title="Check the whole setup, with a fix for what it finds" onclick={() => nav.go('doctor')}>Doctor</Button>
      <Button size="sm" variant="ghost" icon="help" onclick={() => nav.openHelp('getting-started')}>Guide</Button>
      {#if dismissible}
        <Button size="sm" variant="ghost" icon="x" onclick={() => checklist.dismiss()}>Hide</Button>
      {/if}
    </div>
  </div>

  <div class="mt-3 h-1.5 overflow-hidden rounded-full bg-card-hi" role="progressbar" aria-valuemin={0} aria-valuemax={items.length} aria-valuenow={done}>
    <div class="h-full rounded-full bg-accent transition-[width] duration-500 ease-out" style:width="{(done / items.length) * 100}%"></div>
  </div>

  <ol class="mt-4 grid gap-1">
    {#each items as item (item.id)}
      <li class="flex items-center gap-3 rounded-ctl px-2 py-1.5 {item.id === next ? 'bg-card-hi' : ''}" data-item={item.id} data-done={item.done}>
        <span
          class="flex size-5 shrink-0 items-center justify-center rounded-full border {item.done ? 'border-ok bg-ok text-surface' : 'border-line text-transparent'}"
          aria-hidden="true"
        >
          <Icon name="check" size={13} />
        </span>
        <div class="min-w-0 flex-1">
          <p class="text-sm {item.done ? 'text-muted line-through decoration-faint' : 'text-fg'}">{item.title}</p>
          {#if !item.done}<p class="text-xs text-faint">{item.hint}</p>{/if}
        </div>
        {#if !item.done}
          <Button size="sm" variant={item.id === next ? 'primary' : 'ghost'} onclick={() => runTry(item.action)}>{item.actionLabel}</Button>
        {/if}
        <span class="sr-only">{item.done ? 'done' : 'to do'}</span>
      </li>
    {/each}
  </ol>
</section>
