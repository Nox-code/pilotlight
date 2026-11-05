<script lang="ts">
  import { api, errorMessage } from '../api';
  import { toasts } from '../stores/toasts.svelte';
  import type { ArtisanResult, Site } from '../types';
  import Button from './Button.svelte';

  interface Props {
    site: Site;
  }
  let { site }: Props = $props();

  const QUICK = ['migrate', 'migrate:status', 'optimize:clear', 'storage:link', 'route:list', 'about'];

  let line = $state('');
  let running = $state<string | null>(null);
  let result = $state<ArtisanResult | null>(null);

  async function run(cmd: string) {
    const c = cmd.trim();
    if (!c || running) return;
    running = c;
    try {
      result = await api.runArtisan(site.name, c);
      if (!result.ok) toasts.push('error', `${result.command} failed${result.code !== null ? ` (exit ${result.code})` : ''}`);
    } catch (e) {
      toasts.push('error', `Artisan: ${errorMessage(e)}`);
    } finally {
      running = null;
    }
  }
</script>

<div class="flex flex-col gap-2">
  <div class="flex flex-wrap items-center gap-2">
    <span class="text-sm text-muted">Artisan</span>
    {#each QUICK as q (q)}
      <Button size="sm" variant="ghost" disabled={running !== null} onclick={() => run(q)}>
        <span class="mono">{running === q ? `${q}...` : q}</span>
      </Button>
    {/each}
  </div>
  <form
    class="flex items-center gap-2"
    onsubmit={(e) => {
      e.preventDefault();
      void run(line);
    }}
  >
    <span class="mono text-sm text-faint">php artisan</span>
    <label class="sr-only" for="artisan-{site.name}">Artisan command</label>
    <input
      id="artisan-{site.name}"
      class="mono h-7 flex-1 rounded-ctl border border-line bg-card px-2 text-sm text-fg placeholder:text-faint"
      placeholder="make:model Post -m"
      spellcheck="false"
      bind:value={line}
    />
    <Button size="sm" type="submit" disabled={running !== null || !line.trim()}>{running && running === line.trim() ? 'Running...' : 'Run'}</Button>
  </form>
  {#if result}
    <div class="rounded-ctl border {result.ok ? 'border-line' : 'border-danger/50'} bg-sidebar">
      <p class="flex items-center gap-2 border-b border-line px-3 py-1.5 text-xs {result.ok ? 'text-ok' : 'text-danger'}">
        <span class="mono">{result.command}</span>
        <span class="ml-auto text-faint">{result.ok ? 'done' : `exit ${result.code ?? '?'}`} in {(result.millis / 1000).toFixed(1)}s</span>
        <button type="button" class="text-faint hover:text-fg" aria-label="Close output" onclick={() => (result = null)}>&times;</button>
      </p>
      <pre class="mono max-h-72 overflow-auto px-3 py-2 text-xs whitespace-pre-wrap break-all select-text">{result.output.trim() || '(no output)'}</pre>
    </div>
  {/if}
</div>
