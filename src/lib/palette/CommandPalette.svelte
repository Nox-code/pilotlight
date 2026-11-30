<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import { api } from '../api';
  import Dialog from '../components/Dialog.svelte';
  import ScriptOutputDialog from '../components/ScriptOutputDialog.svelte';
  import { nav } from '../stores/nav.svelte';
  import { php } from '../stores/php.svelte';
  import type { ActionOffer, AppConfig, ScriptInfo } from '../types';
  import { checklist } from '../help/checklist.svelte';
  import { buildActions, filterActions, type Action } from './actions';

  let query = $state('');
  let active = $state(0);
  let config = $state<AppConfig | null>(null);
  let scriptList = $state<ScriptInfo[]>([]);
  let globalOffers = $state<ActionOffer[]>([]);
  let siteOffers = $state<[string, ActionOffer[]][]>([]);
  let list = $state<HTMLUListElement>();

  const actions = $derived(buildActions({ config, scripts: scriptList, globalOffers, siteOffers }));
  const shown = $derived(filterActions(actions, query));
  const activeId = $derived.by(() => {
    const a = shown[active];
    return a ? `pal-${a.id}` : undefined;
  });

  // Subscribes to php events for the app's lifetime so palette/tray-started switches report progress.
  onMount(() => php.init());

  // Reset and refresh the dynamic sources each time the palette opens.
  $effect(() => {
    if (!nav.paletteOpen) return;
    // Only paletteOpen is a dependency; reading php.state etc. must not re-run this and wipe the query.
    untrack(() => {
      checklist.markPalette();
      query = '';
      active = 0;
      api.getConfig().then(
        (c) => (config = c),
        () => (config = null),
      );
      api.listScripts().then(
        (s) => (scriptList = s),
        () => (scriptList = []),
      );
      api.actionOffers().then(
        (o) => (globalOffers = o),
        () => (globalOffers = []),
      );
      api.siteActionOffers().then(
        (o) => (siteOffers = o),
        () => (siteOffers = []),
      );
      if (php.state === null) void php.refresh();
    });
  });

  // Keep the highlighted row visible.
  $effect(() => {
    void active;
    void tick().then(() => list?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' }));
  });

  // The input mounts just before Dialog calls showModal(), which would move focus to the
  // header's Close button; defer one frame so the search box wins on every open.
  function focusOnMount(node: HTMLInputElement) {
    const id = requestAnimationFrame(() => node.focus());
    return { destroy: () => cancelAnimationFrame(id) };
  }

  function run(a: Action | undefined) {
    if (!a || a.disabled) return;
    nav.paletteOpen = false;
    void a.run();
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      if (shown.length) active = (active + 1) % shown.length;
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      if (shown.length) active = (active - 1 + shown.length) % shown.length;
    } else if (e.key === 'Enter') {
      e.preventDefault();
      run(shown[active]);
    }
  }
</script>

<Dialog open={nav.paletteOpen} title="Command palette" onclose={() => (nav.paletteOpen = false)} width="38rem">
  <input
    use:focusOnMount
    type="text"
    role="combobox"
    aria-expanded="true"
    aria-controls="pal-list"
    aria-activedescendant={activeId}
    aria-label="Search commands"
    autocomplete="off"
    spellcheck="false"
    class="mb-3 h-10 w-full rounded-ctl border border-line bg-surface px-3 text-lg text-fg placeholder:text-faint"
    placeholder="Type a command, e.g. restart apache"
    bind:value={query}
    oninput={() => (active = 0)}
    onkeydown={onKeydown}
  />
  {#if shown.length === 0}
    <p class="py-6 text-center text-muted">Nothing matches "{query}".</p>
  {/if}
  <ul id="pal-list" role="listbox" aria-label="Commands" bind:this={list} class="-mx-2 max-h-[50vh] overflow-auto">
    {#each shown as a, i (a.id)}
      <!-- Keyboard access is handled by the combobox input (aria-activedescendant). -->
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <li
        id="pal-{a.id}"
        role="option"
        aria-selected={i === active}
        aria-disabled={a.disabled ? 'true' : undefined}
        class="flex items-center justify-between gap-3 rounded-ctl px-3 py-2 {a.disabled
          ? 'cursor-not-allowed opacity-40'
          : 'cursor-pointer'} {a.group === 'Danger'
          ? 'text-danger'
          : i === active
            ? 'text-fg'
            : 'text-muted'} {i === active ? 'bg-card-hi' : ''}"
        onmousemove={() => (active = i)}
        onclick={() => run(a)}
      >
        <span class="min-w-0 truncate">{a.label}</span>
        <span class="flex shrink-0 items-center gap-2 text-xs text-faint">
          {#if a.hint}<span class="max-w-52 truncate">{a.hint}</span>{/if}
          <span class="rounded border border-line px-1.5 py-0.5">{a.group}</span>
        </span>
      </li>
    {/each}
  </ul>
</Dialog>

<ScriptOutputDialog />
