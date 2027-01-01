<script lang="ts">
  import { api } from '../api';
  import { actions } from '../stores/actions.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import { errorMessage } from '../api';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';

  const run = $derived(actions.current);
  /** Step whose output is shown (the running one, else the first failure, else the last). */
  let picked = $state<number | null>(null);
  const shown = $derived.by(() => {
    if (!run) return null;
    if (picked !== null) return picked;
    const live = run.steps.findIndex((s) => s.status === 'running');
    if (live >= 0) return live;
    const failed = run.steps.findIndex((s) => s.status === 'failed');
    if (failed >= 0) return failed;
    const withOutput = run.steps.map((s, i) => (s.lines.length ? i : -1)).filter((i) => i >= 0);
    return withOutput.at(-1) ?? null;
  });
  const lines = $derived(shown !== null ? (run?.steps[shown]?.lines ?? []) : []);

  let outEl = $state<HTMLPreElement>();
  $effect(() => {
    void lines.length;
    outEl?.scrollTo({ top: outEl.scrollHeight });
  });

  // a new run starts with automatic step following
  $effect(() => {
    void run?.runId;
    picked = null;
  });

  const missing = $derived(
    run?.phase === 'prepare' ? run.offer.inputs.filter((i) => !i.optional && !(run.inputs[i.id] ?? '').trim()) : [],
  );
  const title = $derived(run ? `${run.offer.label}${run.where ? ` · ${run.where}` : ''}` : 'Action');

  const icon = {
    pending: 'chevron',
    running: 'restart',
    ok: 'check',
    failed: 'x',
    skipped: 'chevron',
  } as const;
  const tone = {
    pending: 'text-faint',
    running: 'text-accent',
    ok: 'text-ok',
    failed: 'text-danger',
    skipped: 'text-faint',
  } as const;
</script>

<Dialog open={actions.open && !!run} {title} onclose={() => actions.close()} width="46rem">
  {#if run}
    <div class="flex flex-col gap-4">
      {#if run.offer.description}
        <p class="text-sm text-muted">{run.offer.description}</p>
      {/if}

      {#if run.phase === 'prepare'}
        {#if run.offer.inputs.length}
          <form
            class="flex flex-col gap-3"
            onsubmit={(e) => {
              e.preventDefault();
              if (!missing.length) void actions.start();
            }}
          >
            {#each run.offer.inputs as input, i (input.id)}
              <div class="flex flex-col gap-1">
                <label class="text-sm text-muted" for="action-input-{input.id}">
                  {input.label}{input.optional ? ' (optional)' : ''}
                </label>
                {#if input.choices?.length}
                  <select
                    id="action-input-{input.id}"
                    class="h-control-md rounded-ctl border border-line bg-surface px-2 text-fg"
                    bind:value={run.inputs[input.id]}
                  >
                    {#if input.optional}<option value="">(none)</option>{/if}
                    {#each input.choices as c (c)}<option value={c}>{c}</option>{/each}
                  </select>
                {:else}
                  <!-- svelte-ignore a11y_autofocus -->
                  <input
                    id="action-input-{input.id}"
                    class="mono h-control-md rounded-ctl border border-line bg-surface px-3 text-fg placeholder:text-faint"
                    placeholder={input.placeholder ?? ''}
                    spellcheck="false"
                    autocomplete="off"
                    autofocus={i === 0}
                    bind:value={run.inputs[input.id]}
                  />
                {/if}
              </div>
            {/each}
            <button type="submit" class="hidden" aria-hidden="true" tabindex="-1"></button>
          </form>
        {/if}
        {#if run.offer.confirm}
          <p class="flex items-start gap-2 rounded-ctl border border-danger/40 bg-danger-dim px-3 py-2 text-danger">
            <Icon name="alert" size={16} class="mt-0.5 shrink-0" />
            {run.offer.confirm}
          </p>
        {/if}
      {/if}

      <ol class="flex flex-col gap-1" aria-label="Steps">
        {#each run.steps as s, i (i)}
          <li>
            <button
              type="button"
              class="flex w-full items-start gap-2 rounded-ctl px-2 py-1 text-left text-sm transition-colors hover:bg-card-hi {shown === i && run.phase !== 'prepare' ? 'bg-card-hi' : ''}"
              onclick={() => (picked = i)}
              disabled={run.phase === 'prepare'}
            >
              <span class="mt-0.5 shrink-0 {tone[s.status]} {s.status === 'running' ? 'animate-spin' : ''}">
                <Icon name={icon[s.status]} size={14} />
              </span>
              <span class="min-w-0 flex-1">
                <span class="mono {s.status === 'skipped' ? 'text-faint line-through decoration-faint/50' : ''}">{s.title}</span>
                {#if s.reason}
                  <span class="block text-xs {s.status === 'failed' ? 'text-danger' : 'text-faint'}">
                    {s.status === 'skipped' ? 'Skipped: ' : ''}{s.reason}
                  </span>
                {/if}
              </span>
            </button>
          </li>
        {/each}
      </ol>

      {#if run.error}
        <p class="text-sm text-danger">{run.error}</p>
      {/if}
      {#if run.report}
        <p class="flex items-center gap-2 text-sm {run.report.ok ? 'text-ok' : 'text-danger'}">
          <Icon name={run.report.ok ? 'check' : 'x'} size={14} />
          {run.report.ok ? 'Done' : run.report.cancelled ? 'Cancelled' : 'Failed'} in {(run.report.millis / 1000).toFixed(1)} s
        </p>
      {/if}

      {#if run.phase !== 'prepare' && lines.length}
        <pre
          bind:this={outEl}
          class="mono h-64 overflow-auto rounded-ctl border border-line bg-surface px-3 py-2 text-xs break-all whitespace-pre-wrap text-muted select-text">{lines.join('\n')}</pre>
      {/if}
    </div>
  {/if}

  {#snippet footer()}
    {#if run?.phase === 'prepare'}
      <Button variant="ghost" onclick={() => actions.close()}>Cancel</Button>
      <Button variant={run.offer.confirm ? 'danger' : 'primary'} icon="play" disabled={missing.length > 0} onclick={() => actions.start()}>
        Run
      </Button>
    {:else if run?.phase === 'running'}
      <Button variant="ghost" onclick={() => actions.close()}>Hide</Button>
      <Button variant="danger" icon="stop" onclick={() => actions.cancel()}>Cancel</Button>
    {:else if run}
      {#if run.report}
        {const log = $derived(run.report.log)}
        <Button variant="ghost" icon="logs" onclick={() => api.openPath(log).catch((e) => toasts.push('error', errorMessage(e)))}>Log file</Button>
      {/if}
      <Button variant="ghost" icon="restart" onclick={() => actions.start()}>Run again</Button>
      <Button variant="primary" onclick={() => actions.close()}>Close</Button>
    {/if}
  {/snippet}
</Dialog>
