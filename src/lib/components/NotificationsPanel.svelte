<script lang="ts">
  import { tick } from 'svelte';
  import { copyText } from '../clipboard';
  import { relTime } from '../format';
  import { nav } from '../stores/nav.svelte';
  import { toasts, type Notice } from '../stores/toasts.svelte';
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';

  let filter = $state<'all' | 'error'>('all');
  let panel = $state<HTMLElement>();
  let copied = $state<number | 'all' | null>(null);
  let confirmClear = $state(false);
  let now = $state(Date.now());

  const errors = $derived(toasts.history.filter((n) => n.kind === 'error').length);
  const shown = $derived(filter === 'error' ? toasts.history.filter((n) => n.kind === 'error') : toasts.history);

  // on open: focus the panel, show the clicked notice (switching filters if it is hidden)
  $effect(() => {
    if (!toasts.panelOpen) {
      confirmClear = false;
      return;
    }
    now = Date.now();
    const focus = toasts.focusId;
    if (focus !== null && filter === 'error' && toasts.history.find((n) => n.id === focus)?.kind !== 'error') filter = 'all';
    void tick().then(() => {
      const el = focus !== null ? panel?.querySelector<HTMLElement>(`[data-notice="${focus}"]`) : null;
      if (el) el.scrollIntoView({ block: 'center' });
      else panel?.querySelector('ol')?.scrollTo({ top: 0 });
      panel?.focus();
    });
    const t = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(t);
  });

  function stamp(at: number): string {
    const d = new Date(at);
    const time = d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
    return d.toDateString() === new Date().toDateString() ? time : `${d.toLocaleDateString()} ${time}`;
  }
  const line = (n: Notice) => `[${new Date(n.at).toLocaleString()}] ${n.kind.toUpperCase()}: ${n.text}`;

  async function copy(what: number | 'all', text: string) {
    if (await copyText(text)) {
      copied = what;
      setTimeout(() => copied === what && (copied = null), 1500);
    } else {
      toasts.push('error', 'Could not copy to the clipboard');
    }
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && toasts.panelOpen) {
      e.preventDefault();
      toasts.close();
    }
  }

  const kindIcon = { error: 'alert', success: 'check', info: 'flame' } as const;
  const kindClass = { error: 'text-danger', success: 'text-ok', info: 'text-muted' } as const;
</script>

<svelte:window onkeydown={onKeydown} />

{#if toasts.panelOpen}
  <button type="button" class="fixed inset-0 z-[90] cursor-default bg-black/30" aria-label="Close notifications" onclick={() => toasts.close()}></button>
  <aside
    bind:this={panel}
    tabindex="-1"
    class="fixed top-0 right-0 bottom-0 z-[95] flex w-[30rem] max-w-full animate-rise flex-col border-l border-line bg-sidebar shadow-2xl outline-none"
    aria-label="Notifications"
  >
    <header class="flex items-center gap-2 border-b border-line px-4 py-3">
      <Icon name="bell" size={17} />
      <h2 class="flex-1 text-lg">Notifications</h2>
      <Button size="sm" variant="ghost" icon="x" aria-label="Close" onclick={() => toasts.close()} />
    </header>

    <div class="flex items-center gap-2 border-b border-line px-4 py-2">
      <div class="inline-flex rounded-ctl border border-line p-0.5" role="radiogroup" aria-label="Show">
        {#each [{ id: 'all', label: `All ${toasts.history.length}` }, { id: 'error', label: `Errors ${errors}` }] as f (f.id)}
          <button
            type="button"
            role="radio"
            aria-checked={filter === f.id}
            class="rounded-[calc(var(--radius-ctl)-2px)] px-2.5 py-0.5 text-sm transition-colors duration-150 {filter === f.id
              ? 'bg-card-hi text-fg'
              : 'text-muted hover:text-fg'}"
            onclick={() => (filter = f.id as 'all' | 'error')}>{f.label}</button
          >
        {/each}
      </div>
      <span class="flex-1"></span>
      <Button size="sm" variant="ghost" icon={copied === 'all' ? 'check' : 'copy'} disabled={!shown.length} onclick={() => copy('all', shown.map(line).join('\n'))}>
        {copied === 'all' ? 'Copied' : 'Copy all'}
      </Button>
      {#if confirmClear}
        <Button size="sm" variant="danger" onclick={() => (toasts.clear(), (confirmClear = false))}>Clear {toasts.history.length}?</Button>
        <Button size="sm" variant="ghost" onclick={() => (confirmClear = false)}>Keep</Button>
      {:else}
        <Button size="sm" variant="ghost" icon="trash" disabled={!toasts.history.length} onclick={() => (confirmClear = true)}>Clear</Button>
      {/if}
    </div>

    {#if shown.length === 0}
      <div class="flex flex-1 flex-col items-center justify-center gap-2 px-8 text-center text-muted">
        <Icon name="bell" size={22} />
        {#if toasts.limit === 0}
          <p>History is off.</p>
        {:else}
          <p>{filter === 'error' ? 'No errors.' : 'Nothing yet.'} Messages Pilotlight shows appear here, newest first.</p>
        {/if}
      </div>
    {:else}
      <ol class="min-h-0 flex-1 divide-y divide-line overflow-auto">
        {#each shown as n (n.id)}
          <li
            data-notice={n.id}
            class="group flex items-start gap-2.5 px-4 py-2.5 {n.id === toasts.focusId ? 'bg-accent-dim ring-1 ring-accent/60 ring-inset' : ''}"
          >
            <span class="mt-0.5 {kindClass[n.kind]}"><Icon name={kindIcon[n.kind]} size={15} /></span>
            <div class="min-w-0 flex-1">
              <p class="text-sm break-words whitespace-pre-wrap select-text {n.kind === 'error' ? 'text-fg' : 'text-muted'}">{n.text}</p>
              <p class="mt-0.5 text-xs text-faint" title={new Date(n.at).toLocaleString()}>{stamp(n.at)} · {relTime(n.at, now)}</p>
            </div>
            <button
              type="button"
              class="mt-0.5 rounded p-1 text-faint opacity-0 transition-opacity group-hover:opacity-100 hover:text-fg focus:opacity-100 {copied === n.id ? 'opacity-100' : ''}"
              title="Copy"
              aria-label="Copy this message"
              onclick={() => copy(n.id, n.text)}
            >
              <Icon name={copied === n.id ? 'check' : 'copy'} size={14} />
            </button>
          </li>
        {/each}
      </ol>
    {/if}

    <footer class="border-t border-line px-4 py-2 text-xs text-faint">
      {toasts.limit === 0 ? 'History is off' : `Keeps the last ${toasts.limit}`}.
      <button type="button" class="text-accent hover:underline" onclick={() => (toasts.close(), nav.go('settings'))}>Change in Settings</button>
    </footer>
  </aside>
{/if}
