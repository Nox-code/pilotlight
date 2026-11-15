<script lang="ts">
  import { toasts } from '../stores/toasts.svelte';
  import Icon from './Icon.svelte';

  const tone = {
    info: 'border-line',
    success: 'border-ok/50',
    error: 'border-danger/60',
  } as const;

  /** Clicking a toast opens it in the history panel, unless the click was selecting its text. */
  function openInHistory(id: number) {
    if (window.getSelection()?.toString()) return;
    toasts.dismiss(id);
    toasts.open(toasts.history.some((n) => n.id === id) ? id : null);
  }
</script>

<div class="pointer-events-none fixed right-4 bottom-4 z-[100] flex w-80 flex-col gap-2" aria-live="polite">
  {#each toasts.items as t (t.id)}
    <div
      class="pointer-events-auto flex animate-rise items-start gap-2.5 rounded-panel border bg-card-hi px-3.5 py-2.5 shadow-lg {tone[
        t.kind
      ]}"
      role={t.kind === 'error' ? 'alert' : 'status'}
    >
      <span class="mt-0.5 {t.kind === 'error' ? 'text-danger' : t.kind === 'success' ? 'text-ok' : 'text-muted'}">
        <Icon name={t.kind === 'error' ? 'alert' : t.kind === 'success' ? 'check' : 'flame'} size={16} />
      </span>
      <!-- a div, not a button: text inside a button can't be selected -->
      <div
        role="button"
        tabindex="0"
        class="min-w-0 flex-1 cursor-pointer text-sm break-words select-text"
        title="Open in notifications"
        onclick={() => openInHistory(t.id)}
        onkeydown={(e) => (e.key === 'Enter' || e.key === ' ') && (e.preventDefault(), openInHistory(t.id))}
      >
        {t.text}
      </div>
      <button type="button" class="text-faint hover:text-fg" aria-label="Dismiss" onclick={() => toasts.dismiss(t.id)}>
        <Icon name="x" size={14} />
      </button>
    </div>
  {/each}
</div>
