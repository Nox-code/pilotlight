<script lang="ts">
  /**
   * Help: the user guide from docs/ (the same Markdown GitHub shows), with working links between
   * guides, "Try it" buttons that do what the text describes, and the getting-started checklist.
   */
  import { tick } from 'svelte';
  import { getVersion } from '@tauri-apps/api/app';
  import { api, errorMessage } from '../lib/api';
  import Checklist from '../lib/components/Checklist.svelte';
  import { ORDER, page, pages, render } from '../lib/help/docs';
  import { runTry } from '../lib/help/try';
  import { nav } from '../lib/stores/nav.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';

  let article = $state<HTMLElement>();
  let version = $state('');

  $effect(() => {
    getVersion()
      .then((v) => (version = v))
      .catch(() => {});
  });

  const current = $derived(page(nav.helpPage) ?? pages[0]!);
  const html = $derived(render(current.slug));
  const index = $derived(pages.findIndex((p) => p.slug === current.slug));
  const prev = $derived(index > 0 ? pages[index - 1] : null);
  const next = $derived(index < pages.length - 1 ? pages[index + 1] : null);

  // After each page or anchor change: scroll to the section, or to the top.
  $effect(() => {
    void html;
    const anchor = nav.helpAnchor;
    void tick().then(() => {
      const el = anchor ? article?.querySelector(`[id="${CSS.escape(anchor)}"]`) : null;
      if (el) el.scrollIntoView({ block: 'start' });
      else article?.closest('main')?.scrollTo({ top: 0 });
    });
  });

  function onClick(e: MouseEvent) {
    const a = (e.target as HTMLElement).closest('a');
    if (!a) return;
    e.preventDefault();
    if (a.dataset.try) void runTry(a.dataset.try);
    else if (a.dataset.doc) {
      const [slug, anchor] = a.dataset.doc.split('#', 2);
      if (slug) nav.openHelp(slug, anchor ?? null);
    } else if (a.dataset.ext) {
      const url = a.dataset.ext;
      // web pages through open_doc_link; local addresses (http://localhost) through open_path
      const open = url.startsWith('https://') ? api.openDocLink(url) : api.openPath(url);
      open.catch((err) => toasts.push('error', `Open ${url}: ${errorMessage(err)}`));
    }
  }

  const projectLinks = [
    { page: 'home', label: 'Pilotlight on GitHub' },
    { page: 'releases', label: 'Releases and changes' },
    { page: 'newIssue', label: 'Report a problem' },
  ] as const;

  function openProject(page: (typeof projectLinks)[number]['page']) {
    api.openProjectPage(page).catch((err) => toasts.push('error', `Open GitHub: ${errorMessage(err)}`));
  }
</script>

<div class="mx-auto grid max-w-6xl grid-cols-[12rem_1fr] gap-8">
  <!-- Stuck to the top while the guide scrolls, so it scrolls on its own when taller than the window
       (header 3.5rem + main's padding). -->
  <div class="sticky top-0 max-h-[calc(100dvh-6.5rem)] self-start overflow-y-auto">

    <nav aria-label="Guides">
      {#each ORDER as group (group.group)}
        <p class="mt-4 mb-1 px-2 text-xs font-semibold tracking-wide text-faint uppercase first:mt-0">{group.group}</p>
        {#each pages.filter((p) => p.group === group.group) as p (p.slug)}
          <button
            type="button"
            class="block w-full rounded-ctl px-2 py-1.5 text-left text-sm transition-colors duration-150 {p.slug === current.slug
              ? 'bg-card text-fg'
              : 'text-muted hover:bg-card/60 hover:text-fg'}"
            aria-current={p.slug === current.slug ? 'page' : undefined}
            onclick={() => nav.openHelp(p.slug)}
          >
            {p.slug === 'README' ? 'Overview' : p.title}
          </button>
        {/each}
      {/each}
    </nav>

    <nav aria-label="Project" class="mt-6 border-t border-line pt-4">
      <p class="mb-1 px-2 text-xs font-semibold tracking-wide text-faint uppercase">Project</p>
      {#each projectLinks as link (link.page)}
        <button
          type="button"
          class="flex w-full items-center gap-1.5 rounded-ctl px-2 py-1.5 text-left text-sm text-muted transition-colors duration-150 hover:bg-card/60 hover:text-fg"
          onclick={() => openProject(link.page)}
        >
          {link.label}
          <svg class="size-3 text-faint" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true">
            <path d="M4 2h6v6M10 2 3 9" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </button>
      {/each}
      <button
        type="button"
        class="flex w-full items-center gap-1.5 rounded-ctl px-2 py-1.5 text-left text-sm text-muted transition-colors duration-150 hover:bg-card/60 hover:text-fg"
        onclick={() => nav.showLogs('pilotlight')}
      >
        Pilotlight's own log
      </button>
    </nav>
  </div>

  <div class="min-w-0 pb-10">
    {#if version}
      <p class="mb-4 text-xs text-faint">Pilotlight {version}</p>
    {/if}
    {#if current.slug === 'README' || current.slug === 'getting-started'}
      <div class="mb-6"><Checklist /></div>
    {/if}

    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
    <article class="doc" bind:this={article} onclick={onClick} data-doc-page={current.slug}>
      <!-- eslint-disable-next-line svelte/no-at-html-tags -- sanitised by DOMPurify in render() -->
      {@html html}
    </article>

    <div class="mt-10 flex justify-between gap-4 border-t border-line pt-4 text-sm">
      {#if prev}
        <button type="button" class="text-left text-muted hover:text-fg" onclick={() => nav.openHelp(prev.slug)}>
          <span class="block text-xs text-faint">Previous</span>{prev.slug === 'README' ? 'Overview' : prev.title}
        </button>
      {:else}<span></span>{/if}
      {#if next}
        <button type="button" class="text-right text-muted hover:text-fg" onclick={() => nav.openHelp(next.slug)}>
          <span class="block text-xs text-faint">Next</span>{next.title}
        </button>
      {/if}
    </div>
  </div>
</div>

<style>
  .doc {
    max-width: 46rem;
    line-height: 1.65;
    color: var(--color-fg);
  }
  .doc :global(h1) {
    font-size: 1.75rem;
    font-weight: 650;
    letter-spacing: -0.01em;
    margin: 0 0 0.75rem;
  }
  .doc :global(h2) {
    font-size: 1.3rem;
    font-weight: 600;
    margin: 2.25rem 0 0.6rem;
    padding-top: 0.25rem;
    scroll-margin-top: 1rem;
  }
  .doc :global(h3) {
    font-size: 1.05rem;
    font-weight: 600;
    margin: 1.5rem 0 0.4rem;
    scroll-margin-top: 1rem;
  }
  .doc :global(p),
  .doc :global(ul),
  .doc :global(ol),
  .doc :global(table),
  .doc :global(details),
  .doc :global(pre) {
    margin: 0 0 0.9rem;
  }
  .doc :global(ul) {
    list-style: disc;
    padding-left: 1.3rem;
  }
  .doc :global(ol) {
    list-style: decimal;
    padding-left: 1.4rem;
  }
  .doc :global(li) {
    margin: 0.2rem 0;
  }
  .doc :global(li::marker) {
    color: var(--color-faint);
  }
  .doc :global(strong) {
    font-weight: 600;
  }
  .doc :global(a) {
    color: var(--color-accent);
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, var(--color-accent) 40%, transparent);
    text-underline-offset: 2px;
    cursor: pointer;
  }
  .doc :global(a:hover) {
    text-decoration-color: currentColor;
  }
  .doc :global(a.try) {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    margin: 0 0.1rem;
    padding: 0.05rem 0.55rem;
    border: 1px solid color-mix(in srgb, var(--color-accent) 45%, transparent);
    border-radius: var(--radius-ctl);
    background: var(--color-accent-dim);
    font-size: 0.9em;
    text-decoration: none;
    white-space: nowrap;
  }
  .doc :global(a.try::before) {
    content: '▸';
    font-size: 0.8em;
  }
  .doc :global(a.try:hover) {
    background: var(--color-accent);
    color: var(--color-surface);
  }
  .doc :global(code) {
    font-family: var(--font-mono, ui-monospace, monospace);
    font-size: 0.88em;
    padding: 0.1rem 0.35rem;
    border-radius: 5px;
    background: var(--color-card-hi);
  }
  .doc :global(pre) {
    padding: 0.8rem 1rem;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-panel);
    background: var(--color-card);
    overflow-x: auto;
  }
  .doc :global(pre code) {
    padding: 0;
    background: none;
  }
  .doc :global(kbd) {
    font-family: var(--font-mono, ui-monospace, monospace);
    font-size: 0.82em;
    padding: 0.05rem 0.4rem;
    border: 1px solid var(--color-line);
    border-bottom-width: 2px;
    border-radius: 5px;
    background: var(--color-card);
  }
  .doc :global(img) {
    display: block;
    max-width: 100%;
    margin: 0.4rem 0 1.1rem;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-panel);
    box-shadow: 0 6px 24px rgb(0 0 0 / 0.25);
  }
  .doc :global(table) {
    width: 100%;
    border-collapse: collapse;
    font-size: 0.93em;
  }
  .doc :global(th),
  .doc :global(td) {
    padding: 0.4rem 0.6rem;
    border-bottom: 1px solid var(--color-line);
    text-align: left;
    vertical-align: top;
  }
  .doc :global(th) {
    color: var(--color-muted);
    font-weight: 600;
  }
  .doc :global(blockquote) {
    padding-left: 1rem;
    border-left: 3px solid var(--color-line);
    color: var(--color-muted);
  }
  .doc :global(details) {
    padding: 0.5rem 0.9rem;
    border: 1px solid var(--color-line);
    border-radius: var(--radius-panel);
    background: var(--color-card);
  }
  .doc :global(summary) {
    cursor: pointer;
    font-weight: 500;
  }
  .doc :global(details[open] summary) {
    margin-bottom: 0.5rem;
  }
  .doc :global(hr) {
    margin: 2rem 0;
    border-color: var(--color-line);
  }
  .doc :global(.alert) {
    margin: 0 0 1rem;
    padding: 0.6rem 0.9rem;
    border-left: 3px solid var(--alert);
    border-radius: 0 var(--radius-ctl) var(--radius-ctl) 0;
    background: color-mix(in srgb, var(--alert) 9%, transparent);
  }
  .doc :global(.alert p:last-child) {
    margin-bottom: 0;
  }
  .doc :global(.alert-title) {
    margin: 0 0 0.2rem;
    color: var(--alert);
    font-size: 0.85em;
    font-weight: 600;
  }
  .doc :global(.alert-note) {
    --alert: var(--color-info);
  }
  .doc :global(.alert-tip) {
    --alert: var(--color-ok);
  }
  .doc :global(.alert-important) {
    --alert: var(--color-accent);
  }
  .doc :global(.alert-warning),
  .doc :global(.alert-caution) {
    --alert: var(--color-danger);
  }
</style>
