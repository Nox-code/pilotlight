<script lang="ts">
  import { PHP_STEPS, php } from '../stores/php.svelte';
  import Icon from './Icon.svelte';

  const current = $derived(PHP_STEPS.findIndex((s) => s.step === php.step));
  const failed = $derived(php.error !== null);
</script>

<ol class="flex flex-col gap-1.5" aria-label="Switch progress">
  {#each PHP_STEPS as s, i (s.step)}
    {@const isDone = current > i || (php.step === 'done' && !failed)}
    {@const isNow = current === i && php.switching}
    {@const isFail = current === i && failed}
    <li
      class="flex items-center gap-3 {isNow ? 'text-bisque' : isDone ? 'text-celadon' : isFail ? 'text-ember' : 'text-dust'}"
      aria-current={isNow ? 'step' : undefined}
    >
      <span
        class="flex size-5 items-center justify-center rounded-full border {isNow
          ? 'animate-breathe border-amber text-amber'
          : isDone
            ? 'border-celadon/60'
            : isFail
              ? 'border-ember/60'
              : 'border-seam'}"
      >
        {#if isDone}<Icon name="check" size={12} />{:else if isFail}<Icon name="x" size={12} />{/if}
      </span>
      <span>{s.label}</span>
      {#if isNow && php.detail}<span class="mono min-w-0 truncate text-xs text-ash">{php.detail}</span>{/if}
    </li>
  {/each}
</ol>
