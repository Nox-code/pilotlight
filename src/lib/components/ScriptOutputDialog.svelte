<script lang="ts">
  import { scripts } from '../stores/scripts.svelte';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';

  const r = $derived(scripts.result);
  const ok = $derived(r !== null && !r.timedOut && r.exitCode === 0);
  const verdict = $derived(
    r === null ? '' : r.timedOut ? 'Timed out' : ok ? 'Finished' : `Exited with code ${r.exitCode ?? 'unknown'}`,
  );
</script>

<Dialog
  open={scripts.open && r !== null}
  title={r ? `Script ${r.name}` : 'Script'}
  onclose={() => (scripts.open = false)}
  width="42rem"
>
  {#if r}
    <p class="mb-3 flex items-center gap-2 text-sm {ok ? 'text-celadon' : 'text-ember'}">
      <span class="font-semibold">{verdict}</span>
      <span class="text-dust">in {(r.durationMs / 1000).toFixed(1)}s</span>
    </p>
    <pre
      class="max-h-[50vh] overflow-auto rounded-ctl border border-seam bg-soot p-3 text-xs leading-relaxed whitespace-pre-wrap">{r.output ||
        '(no output)'}</pre>
    <p class="mt-3 text-xs text-dust">Full log: <span class="mono select-text">{r.logPath}</span></p>
  {/if}
  {#snippet footer()}
    <Button onclick={() => (scripts.open = false)}>Close</Button>
  {/snippet}
</Dialog>
