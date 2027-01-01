<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { getVersion } from '@tauri-apps/api/app';
  import { copyForAi, siteOfSource } from '../lib/aiCopy';
  import { api, errorMessage } from '../lib/api';
  import { copyText } from '../lib/clipboard';
  import Button from '../lib/components/Button.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import { nav } from '../lib/stores/nav.svelte';
  import { php } from '../lib/stores/php.svelte';
  import { schedules } from '../lib/stores/schedules.svelte';
  import { shares } from '../lib/stores/shares.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { sites } from '../lib/stores/sites.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import { countLevels, filterEntries, parseEntries, type LevelFilter, type LogEntry } from '../lib/logparse';
  import type { LogSource } from '../lib/types';

  const MAX_LINES = 5000;
  const POLL_MS = 1000;
  const FIRST_READ_BYTES = 65536;

  interface Group {
    name: string;
    label: string;
    sources: LogSource[];
  }
  /** Pilotlight's own log; `pilotlight.log.1` joins once the log has rotated. */
  let appLogs = $state<LogSource[]>([]);
  const groups = $derived<Group[]>([
    ...services.list.filter((s) => s.logs.length > 0).map((s) => ({ name: s.name, label: s.label, sources: s.logs })),
    ...(sites.state?.sites ?? [])
      .filter((s) => s.logs.length > 0)
      .map((s) => ({ name: `site:${s.name}`, label: s.laravel ? `${s.domain} (Laravel)` : s.domain, sources: s.logs })),
    ...(schedules.state?.schedules.length ? [{ name: 'schedules', label: 'Schedules', sources: schedules.state.schedules.map((s) => s.log) }] : []),
    ...(shares.state?.shares.length ? [{ name: 'share', label: 'Sharing', sources: shares.state.shares.map((s) => s.log) }] : []),
    ...(appLogs.length ? [{ name: 'pilotlight', label: 'Pilotlight', sources: appLogs }] : []),
  ]);

  async function refreshAppLogs() {
    try {
      appLogs = await api.appLogSources();
    } catch {
      // Not fatal: the other logs still show.
    }
  }

  let version = '';

  onMount(() => {
    getVersion()
      .then((v) => (version = v))
      .catch(() => {});
    if (php.state === null && !php.loading) void php.refresh(); // for "Copy for AI"
    void sites.refresh(); // Laravel logs appear and rotate (daily files) while Pilotlight runs
    void refreshAppLogs();
  });
  const all = $derived(groups.flatMap((g) => g.sources));

  let chosen = $state<string | null>(null);
  const selected = $derived(all.find((s) => s.id === chosen) ?? all[0] ?? null);

  const selectedId = $derived(selected?.id ?? null);

  // "Logs" on a dashboard card: open that service's first source, once the list has it.
  $effect(() => {
    const want = nav.logService;
    if (!want) return;
    const g = groups.find((x) => x.name === want);
    if (g) {
      const wanted = nav.logSourceId;
      chosen = (wanted && g.sources.find((s) => s.id === wanted)?.id) || (g.sources[0]?.id ?? null);
      nav.logService = null;
      nav.logSourceId = null;
    }
  });

  let lines = $state.raw<string[]>([]);
  /** Lines dropped off the front (MAX_LINES), so entry keys stay stable as the buffer slides. */
  let base = $state(0);
  /** "Clear view": absolute line number before which nothing is shown. */
  let hideBefore = $state(0);
  let tail = $state('');
  let level = $state<LevelFilter>('all');
  let query = $state('');
  let expanded = $state<Record<number, boolean>>({});
  let exists = $state(true);
  let readError = $state<string | null>(null);
  let follow = $state(true);
  let viewport = $state<HTMLDivElement>();

  const COPY_KEY = 'pilotlight.logs.copyOnSelect';
  let copyOnSelect = $state(localStorage.getItem(COPY_KEY) === '1');
  $effect(() => localStorage.setItem(COPY_KEY, copyOnSelect ? '1' : '0'));
  let lastCopied = '';

  /** "Copy on select": when a mouse or Shift+arrow selection inside the log ends, copy it. */
  function copySelection() {
    if (!copyOnSelect || !viewport) return;
    const sel = window.getSelection();
    const text = sel?.toString() ?? '';
    if (!sel || !text.trim() || !viewport.contains(sel.anchorNode) || !viewport.contains(sel.focusNode)) {
      lastCopied = '';
      return;
    }
    if (text === lastCopied) return;
    lastCopied = text;
    navigator.clipboard.writeText(text).then(
      () => toasts.push('success', `Copied ${text.length.toLocaleString()} character${text.length === 1 ? '' : 's'}`),
      (e) => toasts.push('error', `Copy: ${errorMessage(e)}`),
    );
  }

  // One polling loop per selected source; the effect cleanup stops it on switch or unmount.
  $effect(() => {
    const id = selectedId;
    lines = [];
    base = 0;
    hideBefore = 0;
    expanded = {};
    tail = '';
    exists = true;
    readError = null;
    if (!id) return;

    let offset: number | null = null;
    let carry = '';
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | undefined;

    async function poll() {
      let behind = false;
      try {
        const chunk = await api.readLog(id!, offset, offset === null ? FIRST_READ_BYTES : null);
        if (stopped) return;
        readError = null;
        exists = chunk.exists;
        if (!chunk.exists) {
          base += lines.length;
          lines = [];
          carry = '';
          tail = '';
        }
        if (chunk.reset) {
          if (id === 'pilotlight:log') void refreshAppLogs(); // it rotated: the previous one is now there
          base += lines.length;
          lines = [];
          carry = '';
        }
        offset = chunk.offset;
        behind = chunk.exists && chunk.offset < chunk.size;
        if (chunk.text.length > 0) {
          const parts = (carry + chunk.text).split('\n');
          carry = parts.pop() ?? '';
          if (parts.length > 0) {
            const next = lines.concat(parts.map((l) => l.replace(/\r$/, '')));
            const drop = Math.max(0, next.length - MAX_LINES);
            base += drop;
            lines = drop ? next.slice(drop) : next;
          }
          tail = carry;
        } else if (chunk.reset) {
          tail = '';
        }
      } catch (e) {
        if (stopped) return;
        readError = errorMessage(e);
      }
      // Catch up immediately while the file holds more than we have read.
      if (!stopped) timer = setTimeout(poll, behind ? 0 : POLL_MS);
    }
    void poll();

    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  });

  const skip = $derived(Math.max(0, hideBefore - base));
  const entries = $derived(parseEntries(tail ? [...lines.slice(skip), tail] : lines.slice(skip)));
  const shown = $derived(filterEntries(entries, level, query));
  const counts = $derived(countLevels(entries));
  const keyOf = (e: LogEntry) => base + skip + e.start;

  function clearView() {
    hideBefore = base + lines.length;
    expanded = {};
  }

  /** "Copy for AI": the entry as Markdown with its trace, versions and what came before it. */
  async function copyEntry(e: LogEntry) {
    if (!selected) return;
    const siteName = siteOfSource(selected.id);
    const site = sites.state?.sites.find((s) => s.name === siteName) ?? null;
    const folder = site?.php ?? php.state?.selected ?? null;
    const text = copyForAi(e, entries, {
      from: site?.domain ?? groups.find((g) => g.sources.some((s) => s.id === selected.id))?.label ?? selected.label,
      log: selected,
      site: site && { url: `${sites.state?.https ? 'https' : 'http'}://${site.domain}`, path: site.path, laravel: site.laravel },
      php: php.state?.versions.find((v) => v.folder === folder)?.version ?? null,
      services: services.list
        .filter((s) => s.enabled && !s.error)
        .map((s) => `${s.label}${s.version ? ` ${s.version}` : ''} (${services.statusOf(s.name)?.state ?? 'unknown'})`),
      pilotlight: version,
    });
    if (await copyText(text)) toasts.push('success', 'Copied for AI, with passwords and keys hidden. Check it for anything private before you share it.');
    else toasts.push('error', 'Could not copy to the clipboard');
  }

  const tone: Record<string, string> = {
    error: 'border-danger text-danger',
    warning: 'border-warn text-warn',
    info: 'border-transparent text-fg',
    debug: 'border-transparent text-faint',
    none: 'border-transparent text-fg',
  };
  const HEAD_MAX = 300;

  $effect(() => {
    void shown;
    if (!follow) return;
    void tick().then(() => {
      if (viewport) viewport.scrollTop = viewport.scrollHeight;
    });
  });

  function onScroll() {
    if (!viewport || !follow) return;
    const gap = viewport.scrollHeight - viewport.scrollTop - viewport.clientHeight;
    if (gap > 48) follow = false;
  }

  async function openFolder() {
    if (!selected) return;
    const p = selected.path;
    // Parent folder of the log file (Windows or POSIX separators).
    const dir = p.slice(0, Math.max(p.lastIndexOf('\\'), p.lastIndexOf('/'))) || p;
    try {
      await api.openPath(dir);
    } catch (e) {
      toasts.push('error', `Open folder: ${errorMessage(e)}`);
    }
  }
</script>

{#if !services.loaded}
  <p class="text-muted" role="status">Loading services...</p>
{:else if all.length === 0}
  <EmptyState icon="logs" title="No logs to show">
    Services declare their logs in their manifests. Add a service or check Settings for your stack root.
  </EmptyState>
{:else}
  <div class="flex h-[calc(100vh-6.5rem)] min-h-96 flex-col gap-3">
    <div class="flex flex-wrap items-center gap-3">
      <label class="flex items-center gap-2 text-muted">
        <span>Log</span>
        <select
          class="h-control-md rounded-ctl border border-line bg-card px-2.5 text-fg"
          value={selected?.id}
          onchange={(e) => (chosen = e.currentTarget.value)}
        >
          {#each groups as g (g.name)}
            <optgroup label={g.label}>
              {#each g.sources as s (s.id)}<option value={s.id}>{s.label}</option>{/each}
            </optgroup>
          {/each}
        </select>
      </label>
      <label class="flex items-center gap-2 text-muted">
        <input type="checkbox" class="size-4 accent-accent" bind:checked={follow} />
        Follow
      </label>
      <label class="flex items-center gap-2 text-muted" title="Copy selected log text to the clipboard as soon as you finish selecting">
        <input type="checkbox" class="size-4 accent-accent" bind:checked={copyOnSelect} />
        Copy on select
      </label>
      <span class="mono min-w-0 flex-1 truncate text-xs text-faint" title={selected?.path}>{selected?.path}</span>
      <Button icon="folder" onclick={openFolder}>Open folder</Button>
    </div>

    <div class="flex flex-wrap items-center gap-3">
      <div class="flex overflow-hidden rounded-ctl border border-line" role="radiogroup" aria-label="Show">
        {#each [['all', `All (${entries.length})`], ['warning', `Warnings and errors (${counts.warning + counts.error})`], ['error', `Errors (${counts.error})`]] as [v, label] (v)}
          <button
            type="button"
            role="radio"
            aria-checked={level === v}
            class="h-8 px-3 text-sm {level === v ? 'bg-card-hi text-fg' : 'text-muted hover:text-fg'} {v === 'error' && counts.error ? 'text-danger' : ''}"
            onclick={() => (level = v as LevelFilter)}
          >
            {label}
          </button>
        {/each}
      </div>
      <label class="sr-only" for="log-search">Search the log</label>
      <input
        id="log-search"
        class="h-8 w-64 rounded-ctl border border-line bg-card px-3 text-sm text-fg placeholder:text-faint"
        placeholder="Search, including stack traces"
        bind:value={query}
      />
      <Button size="sm" variant="ghost" icon="x" onclick={clearView} title="Hide what is loaded now; new lines still appear. The file is not changed.">
        Clear view
      </Button>
    </div>

    <!-- Scrollable region must be keyboard focusable. -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
    <div
      bind:this={viewport}
      onscroll={onScroll}
      onmouseup={() => setTimeout(copySelection)}
      onkeyup={(e) => e.shiftKey && copySelection()}
      class="min-h-80 flex-1 cursor-text overflow-auto rounded-panel border border-line bg-sidebar p-3 select-text"
      role="log"
      aria-label="Log output"
      tabindex="0"
    >
      {#if readError}
        <p class="mb-2 text-danger" role="alert">Could not read this log: {readError}</p>
      {/if}
      {#if !exists}
        <p class="text-muted">
          This log file does not exist yet. It appears once the service has written to it.
        </p>
      {:else if entries.length === 0 && !readError}
        <p class="text-faint">{hideBefore ? 'Nothing new since you cleared the view.' : 'The log is empty.'}</p>
      {:else if shown.length === 0}
        <p class="text-faint">No entries match.</p>
      {/if}
      <div class="mono flex flex-col gap-px text-xs leading-relaxed">
        {#each shown as e (keyOf(e))}
          {const k = $derived(keyOf(e))}
          {const open = $derived(expanded[k] ?? (!e.laravel && e.body.length <= 20))}
          {const long = $derived(e.head.length > HEAD_MAX)}
          <div class="group relative border-l-2 pl-2 {tone[e.level ?? 'none']}">
            <div class="flex items-start gap-1.5">
              {#if e.body.length || long}
                <button
                  type="button"
                  class="mt-0.5 shrink-0 text-faint hover:text-fg"
                  aria-expanded={open}
                  aria-label={open ? 'Fold' : 'Unfold'}
                  onclick={() => (expanded[k] = !open)}
                >
                  <span class="inline-block transition-transform {open ? 'rotate-90' : ''}">&#9656;</span>
                </button>
              {/if}
              <span class="min-w-0 flex-1 whitespace-pre-wrap break-all">{open || !long ? e.head : e.head.slice(0, HEAD_MAX) + '...'}</span>
            </div>
            <!-- Tab stops on warnings and errors only: a log can hold thousands of plain lines. -->
            <button
              type="button"
              tabindex={e.level === 'error' || e.level === 'warning' ? 0 : -1}
              class="absolute top-0 right-0 rounded-ctl border border-line bg-card px-1.5 font-sans text-muted opacity-0 select-none group-hover:opacity-100 hover:text-fg focus-visible:opacity-100"
              title="Copy this entry as Markdown for an AI assistant: its stack trace, versions and what came before it, with passwords and keys hidden"
              onclick={() => copyEntry(e)}
            >
              Copy for AI
            </button>
            {#if e.body.length}
              {#if open}
                <pre class="whitespace-pre-wrap break-all pl-4 text-muted">{e.body.join('\n')}</pre>
              {:else}
                <button type="button" class="pl-4 text-faint hover:text-fg" onclick={() => (expanded[k] = true)}>
                  {e.body.length} more line{e.body.length === 1 ? '' : 's'}
                </button>
              {/if}
            {/if}
          </div>
        {/each}
      </div>
    </div>
    <p class="text-xs text-faint">Showing the last {MAX_LINES.toLocaleString()} lines. {lines.length.toLocaleString()} loaded.</p>
  </div>
{/if}
