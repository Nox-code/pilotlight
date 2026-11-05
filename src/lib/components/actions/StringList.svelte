<script lang="ts">
  /** Edits a list of short strings as chips: type and press Enter to add. */
  interface Props {
    values: string[] | undefined;
    onchange: (v: string[]) => void;
    placeholder?: string;
    id?: string;
    mono?: boolean;
  }
  let { values, onchange, placeholder = 'Type and press Enter', id, mono = true }: Props = $props();
  let draft = $state('');

  function add() {
    const v = draft.trim();
    if (!v) return;
    onchange([...(values ?? []), v]);
    draft = '';
  }
</script>

<div class="flex min-h-8 flex-wrap items-center gap-1.5 rounded-ctl border border-line bg-surface px-1.5 py-1">
  {#each values ?? [] as v, i (i)}
    <span class="inline-flex items-center gap-1 rounded bg-card-hi px-1.5 py-0.5 text-xs {mono ? 'mono' : ''}">
      {v}
      <button
        type="button"
        class="text-faint hover:text-danger"
        aria-label="Remove {v}"
        onclick={() => onchange((values ?? []).filter((_, j) => j !== i))}>&times;</button
      >
    </span>
  {/each}
  <input
    {id}
    class="h-6 min-w-32 flex-1 bg-transparent px-1 text-sm text-fg placeholder:text-faint focus:outline-none {mono ? 'mono' : ''}"
    {placeholder}
    spellcheck="false"
    bind:value={draft}
    onkeydown={(e) => {
      if (e.key === 'Enter') {
        e.preventDefault();
        add();
      } else if (e.key === 'Backspace' && !draft && values?.length) {
        onchange(values.slice(0, -1));
      }
    }}
    onblur={add}
  />
</div>
