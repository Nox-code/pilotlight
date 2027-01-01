<script lang="ts">
  import { PHP_STEPS, php } from '../stores/php.svelte';
  import Icon from './Icon.svelte';

  const current = $derived(PHP_STEPS.findIndex((s) => s.step === php.step));
  const failed = $derived(php.error !== null);
</script>

<ol class="flex flex-col gap-1.5" aria-label="Switch progress">
  {#each PHP_STEPS as s, i (s.step)}
    {const isDone = $derived(current > i || (php.step === 'done' && !failed))}
    {const isNow = $derived(current === i && php.switching)}
    {const isFail = $derived(current === i && failed)}
    <li
      class="flex items-center gap-3 {isNow ? 'text-fg' : isDone ? 'text-ok' : isFail ? 'text-danger' : 'text-faint'}"
      aria-current={isNow ? 'step' : undefined}
    >
      <span
        class="flex size-5 items-center justify-center rounded-full border {isNow
          ? 'animate-breathe border-accent text-accent'
          : isDone
            ? 'border-ok/60'
            : isFail
              ? 'border-danger/60'
              : 'border-line'}"
      >
        {#if isDone}<Icon name="check" size={12} />{:else if isFail}<Icon name="x" size={12} />{/if}
      </span>
      <span>{s.label}</span>
      {#if isNow && php.detail}<span class="mono min-w-0 truncate text-xs text-muted">{php.detail}</span>{/if}
    </li>
  {/each}
</ol>
