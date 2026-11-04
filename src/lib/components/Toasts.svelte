<script lang="ts">
  import { toasts } from '../stores/toasts.svelte';
  import Icon from './Icon.svelte';

  const tone = {
    info: 'border-seam',
    success: 'border-celadon/50',
    error: 'border-ember/60',
  } as const;
</script>

<div class="pointer-events-none fixed right-4 bottom-4 z-[100] flex w-80 flex-col gap-2" aria-live="polite">
  {#each toasts.items as t (t.id)}
    <div
      class="pointer-events-auto flex animate-rise items-start gap-2.5 rounded-panel border bg-clay-hi px-3.5 py-2.5 shadow-lg {tone[
        t.kind
      ]}"
      role={t.kind === 'error' ? 'alert' : 'status'}
    >
      <span class="mt-0.5 {t.kind === 'error' ? 'text-ember' : t.kind === 'success' ? 'text-celadon' : 'text-ash'}">
        <Icon name={t.kind === 'error' ? 'alert' : t.kind === 'success' ? 'check' : 'flame'} size={16} />
      </span>
      <p class="min-w-0 flex-1 text-sm break-words select-text">{t.text}</p>
      <button type="button" class="text-dust hover:text-bisque" aria-label="Dismiss" onclick={() => toasts.dismiss(t.id)}>
        <Icon name="x" size={14} />
      </button>
    </div>
  {/each}
</div>
