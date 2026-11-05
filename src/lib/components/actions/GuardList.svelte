<script lang="ts">
  import { describeGuard, GUARD_KINDS, guardText, TOOLS } from '../../actionsMeta';
  import { services } from '../../stores/services.svelte';
  import Button from '../Button.svelte';

  /** Edits a list of guards (`when` / `only_if`) with a builder row. */
  interface Props {
    values: string[] | undefined;
    onchange: (v: string[]) => void;
    /** Shown when the list is empty. */
    empty: string;
  }
  let { values, onchange, empty }: Props = $props();

  let adding = $state(false);
  let kindKey = $state('laravel');
  let arg = $state('');
  let negate = $state(false);
  const kind = $derived(GUARD_KINDS.find((k) => k.key === kindKey) ?? GUARD_KINDS[0]!);
  const ready = $derived(kind.arg === 'none' || arg.trim() !== '');

  function add() {
    if (!ready) return;
    onchange([...(values ?? []), guardText(kind, arg, negate)]);
    arg = '';
    negate = false;
    adding = false;
  }
</script>

<div class="flex flex-col gap-1.5">
  <div class="flex flex-wrap items-center gap-1.5">
    {#each values ?? [] as g, i (i)}
      <span class="inline-flex items-center gap-1 rounded-full border border-line bg-card-hi px-2 py-0.5 text-xs" title={g}>
        {describeGuard(g)}
        <button type="button" class="text-faint hover:text-danger" aria-label="Remove {g}" onclick={() => onchange((values ?? []).filter((_, j) => j !== i))}
          >&times;</button
        >
      </span>
    {:else}
      <span class="text-xs text-faint">{empty}</span>
    {/each}
    {#if !adding}
      <button type="button" class="text-xs text-accent hover:underline" onclick={() => (adding = true)}>+ condition</button>
    {/if}
  </div>
  {#if adding}
    <div class="flex flex-wrap items-center gap-1.5 rounded-ctl border border-line bg-surface px-2 py-1.5">
      <label class="flex items-center gap-1 text-xs text-muted"><input type="checkbox" class="accent-accent" bind:checked={negate} /> Not</label>
      <select class="h-7 rounded-ctl border border-line bg-card px-1.5 text-sm" bind:value={kindKey} aria-label="Condition">
        {#each GUARD_KINDS as k (k.key)}<option value={k.key}>{k.label}</option>{/each}
      </select>
      {#if kind.arg === 'service'}
        <select class="h-7 rounded-ctl border border-line bg-card px-1.5 text-sm" bind:value={arg} aria-label="Service">
          <option value="" disabled>service</option>
          {#each services.list as s (s.name)}<option value={s.name}>{s.label}</option>{/each}
        </select>
      {:else if kind.arg === 'tool'}
        <select class="h-7 rounded-ctl border border-line bg-card px-1.5 text-sm" bind:value={arg} aria-label="Tool">
          <option value="" disabled>tool</option>
          {#each TOOLS as t (t)}<option value={t}>{t}</option>{/each}
        </select>
      {:else if kind.arg !== 'none'}
        <input
          class="mono h-7 w-48 rounded-ctl border border-line bg-card px-2 text-sm placeholder:text-faint"
          placeholder={kind.placeholder}
          spellcheck="false"
          aria-label="Value"
          bind:value={arg}
          onkeydown={(e) => e.key === 'Enter' && (e.preventDefault(), add())}
        />
      {/if}
      <Button size="sm" disabled={!ready} onclick={add}>Add</Button>
      <Button size="sm" variant="ghost" onclick={() => (adding = false)}>Cancel</Button>
    </div>
  {/if}
</div>
