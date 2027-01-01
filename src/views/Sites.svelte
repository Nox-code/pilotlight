<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage } from '../lib/api';
  import Button from '../lib/components/Button.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import NewSiteDialog from '../lib/components/NewSiteDialog.svelte';
  import SiteProcs from '../lib/components/SiteProcs.svelte';
  import { nav } from '../lib/stores/nav.svelte';
  import { php } from '../lib/stores/php.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { shares } from '../lib/stores/shares.svelte';
  import { sites } from '../lib/stores/sites.svelte';
  import { stack } from '../lib/stores/stack.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { Site, WebServer } from '../lib/types';

  let filter = $state('');
  let openProcs = $state<string | null>(null);
  let newSite = $state(false);
  // "New site" from elsewhere (the checklist, a Help "Try it" link)
  $effect(() => {
    if (nav.intent === 'new-site') {
      nav.intent = null;
      newSite = true;
    }
  });
  const runningProcs = (s: Site) =>
    s.procs.filter((p) => ['running', 'starting'].includes(services.statusOf(p.key)?.state ?? 'stopped')).length;

  onMount(() => {
    void shares.refresh();
    void sites.refresh();
    if (php.state === null) void php.refresh();
  });

  const phpVersions = $derived((php.state?.versions ?? []).filter((v) => v.hasCgi));
  const stackPhp = $derived(php.state?.versions.find((v) => v.folder === php.state?.selected)?.version ?? null);

  const st = $derived(sites.state);
  const shown = $derived((st?.sites ?? []).filter((s) => s.name.includes(filter.trim().toLowerCase())));
  /** The active web server is running. */
  const apacheUp = $derived(services.statusOf(st?.webServer ?? 'apache')?.state === 'running');
  const webLabel = $derived(st?.webServer === 'nginx' ? 'Nginx' : 'Apache');
  const needsInclude = $derived(!!st?.include && !st.include.included && ((st?.sites.length ?? 0) > 0 || st?.webServer === 'nginx'));

  async function attempt(label: string, fn: () => Promise<unknown>) {
    try {
      await fn();
    } catch (e) {
      toasts.push('error', `${label}: ${errorMessage(e)}`);
    }
  }

  const ready = (s: Site) => s.vhost && s.hosts;
</script>

{#if st === null && sites.loadError}
  <EmptyState icon="globe" title="Could not read sites">
    <p>{sites.loadError}</p>
    <div class="mt-3"><Button onclick={() => sites.refresh()}>Try again</Button></div>
  </EmptyState>
{:else if st === null}
  <p class="text-muted" role="status">Looking for sites...</p>
{:else}
  <div class="mx-auto flex max-w-5xl flex-col gap-4">
    <section class="flex flex-wrap items-center gap-x-6 gap-y-3 rounded-panel border border-line bg-card px-4 py-3" aria-label="Sites setup">
      <p class="min-w-0 flex-1 text-sm text-muted">
        Every folder in <button type="button" class="mono text-fg hover:underline" onclick={() => attempt('Open folder', () => api.openPath(st.dir))}>{st.dir}</button>
        is served at <span class="mono text-fg">http://&lt;folder&gt;.{st.tld}</span>.
        <button type="button" class="text-accent hover:underline" onclick={() => nav.go('settings')}>Change</button>
      </p>
      {#if sites.pendingCount > 0}
        <span class="text-sm text-accent">
          {sites.pendingCount} change{sites.pendingCount === 1 ? '' : 's'} to apply
        </span>
        <Button
          variant="primary"
          icon="check"
          disabled={sites.applying || stack.busy || !st.hasApache}
          title={st.hostsMissing.length ? 'Updating the hosts file asks for administrator permission' : undefined}
          onclick={() => sites.apply()}
        >
          {sites.applying ? 'Applying...' : 'Apply'}
        </Button>
      {:else if st.sites.length}
        <span class="inline-flex items-center gap-1.5 text-sm text-ok"><Icon name="check" size={14} /> In sync</span>
      {/if}
      <Button variant="ghost" icon="restart" onclick={() => sites.refresh()}>Rescan</Button>
      <Button icon="plus" disabled={!st.dirExists} onclick={() => (newSite = true)}>New site</Button>
    </section>

    <section class="flex flex-wrap items-center gap-3 rounded-panel border border-line bg-card px-4 py-3" aria-label="Web server">
      <span class="font-medium">Web server</span>
      <div class="inline-flex rounded-ctl border border-line p-0.5" role="radiogroup" aria-label="Which web server serves the sites">
        {#each [{ id: 'apache', label: 'Apache' }, { id: 'nginx', label: 'Nginx' }] as w (w.id)}
          {const active = $derived(st.webServer === w.id)}
          {const unavailable = $derived(!active && (w.id === 'nginx' ? !st.hasNginx : !st.hasApacheServer))}
          <button
            type="button"
            role="radio"
            aria-checked={active}
            disabled={sites.applying || stack.busy || unavailable}
            title={unavailable ? `Install ${w.label} on the Setup page first` : undefined}
            class="rounded-[calc(var(--radius-ctl)-2px)] px-3 py-1 text-sm transition-colors duration-150 disabled:opacity-40 {active
              ? 'bg-card-hi text-fg'
              : 'text-muted hover:text-fg'}"
            onclick={() => sites.setWebServer(w.id as WebServer)}>{w.label}</button
          >
        {/each}
      </div>
      <span class="min-w-0 flex-1 text-sm text-muted">
        {#if st.webServer === 'nginx'}
          PHP runs as a separate FastCGI service on 127.0.0.1:9001, using the stack’s PHP.
        {:else}
          PHP runs inside Apache through mod_fcgid; each site can pin its own PHP version.
        {/if}
      </span>
      {#if !st.hasNginx && st.webServer !== 'nginx'}
        <Button size="sm" variant="ghost" onclick={() => nav.go('setup')}>Install Nginx</Button>
      {/if}
    </section>

    <section class="flex flex-wrap items-center gap-3 rounded-panel border border-line bg-card px-4 py-3" aria-label="HTTPS">
      <span class="font-medium">HTTPS</span>
      {#if !st.https}
        <span class="min-w-0 flex-1 text-sm text-muted">
          Off. Turning it on creates a certificate authority that only covers <span class="mono">.{st.tld}</span> and
          localhost, and asks Windows to trust it for your user (Windows shows a confirmation).
        </span>
        <Button disabled={sites.applying || stack.busy || !st.hasApache} onclick={() => sites.setHttps(true)}>Turn on</Button>
      {:else}
        {#if st.caTrusted}
          <span class="inline-flex items-center gap-1.5 text-sm text-ok"><Icon name="check" size={14} /> On, certificate trusted</span>
        {:else}
          <span class="text-sm text-warn">On, but Windows does not trust Pilotlight's certificate yet</span>
          <Button size="sm" variant="primary" disabled={sites.applying} onclick={() => sites.setHttps(true)}>Trust it</Button>
        {/if}
        <span class="min-w-0 flex-1 text-xs text-faint">
          Chrome and Edge use the Windows store. Firefox may need a restart. Windows <span class="mono">curl</span>
          needs <span class="mono">--ssl-no-revoke</span> (a local certificate has no revocation list).
        </span>
        <Button size="sm" variant="ghost" disabled={sites.applying || stack.busy} onclick={() => sites.setHttps(false)}>Turn off</Button>
        <Button size="sm" variant="ghost" disabled={sites.applying || stack.busy} onclick={() => sites.untrust()}>Remove certificate</Button>
      {/if}
    </section>

    {#if !st.hasApache}
      <p class="rounded-panel border border-danger/40 bg-danger-dim px-4 py-3 text-danger">
        Sites are served by {webLabel}, and {webLabel} is not installed or configured.
        <button type="button" class="underline" onclick={() => nav.go('setup')}>Open Setup</button>
      </p>
    {/if}
    {#if st.hostsMissing.length > 0}
      <p class="text-sm text-muted">
        Apply adds {st.hostsMissing.length} name{st.hostsMissing.length === 1 ? '' : 's'} to the Windows hosts file, in a
        block Pilotlight manages. Windows asks for administrator permission once.
      </p>
    {/if}
    {#if needsInclude}
      <p class="text-sm text-muted">
        Apply also adds one <span class="mono">{st.webServer === 'nginx' ? 'include' : 'IncludeOptional'}</span> line to
        <span class="mono">{st.include?.mainConfig ?? (st.webServer === 'nginx' ? 'nginx.conf' : 'httpd.conf')}</span> (backed up first) so
        {webLabel} loads <span class="mono">{st.vhostDir}</span>.
      </p>
    {/if}
    {#if st.pending > 0 && !apacheUp && services.statusOf(st.webServer)}
      <p class="text-sm text-muted">{webLabel} is stopped; the new sites work once it starts.</p>
    {/if}

    {#if !st.dirExists}
      <EmptyState icon="folder" title="The sites folder does not exist">
        Create <span class="mono">{st.dir}</span> or choose another folder in Settings.
      </EmptyState>
    {:else if st.sites.length === 0}
      <EmptyState icon="globe" title="No sites yet">
        Create one with <button type="button" class="text-accent hover:underline" onclick={() => (newSite = true)}>New site</button>,
        or make a folder in <span class="mono">{st.dir}</span> and Rescan.
      </EmptyState>
    {:else}
      <div class="flex items-center gap-3">
        <label class="sr-only" for="site-filter">Filter sites</label>
        <input
          id="site-filter"
          class="h-control-md w-60 rounded-ctl border border-line bg-card px-3 text-fg placeholder:text-faint"
          placeholder="Filter {st.sites.length} sites"
          bind:value={filter}
        />
        <Button variant="ghost" icon="terminal" onclick={() => attempt('Terminal', () => api.openTerminal(st.dir))}>
          Terminal in sites folder
        </Button>
      </div>

      <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card">
        {#each shown as s (s.name)}
          <li>
            <div class="flex items-center gap-4 px-4 py-row">
              <span
                class="size-2.5 shrink-0 rounded-full {ready(s) ? 'bg-ok' : 'bg-accent'}"
                title={ready(s) ? 'Ready' : 'Waiting for Apply'}
              ></span>
              <div class="min-w-0 flex-1">
                <p class="flex items-center gap-2">
                  <button
                    type="button"
                    class="text-lg font-semibold hover:text-accent hover:underline"
                    title="Open http://{s.domain}"
                    onclick={() => attempt('Open site', () => api.openSite(s.name))}
                  >
                    {s.domain}
                  </button>
                  {#if s.laravel}
                    <span class="rounded-full bg-danger-dim px-2 py-0.5 text-xs text-danger">Laravel</span>
                  {/if}
                  {#if shares.live(s.name)}
                    {const sh = $derived(shares.live(s.name)!)}
                    <button
                      type="button"
                      class="rounded-full bg-ok/15 px-2 py-0.5 text-xs text-ok hover:underline"
                      title={sh.url ? `Shared at ${sh.url}` : 'Opening the tunnel'}
                      onclick={() => (openProcs = s.name)}>shared</button
                    >
                  {/if}
                  {#if s.node && s.node.ok === false}
                    <span
                      class="rounded-full bg-warn-dim px-2 py-0.5 text-xs text-warn"
                      title="Set in {s.node.source}. Pilotlight would run Node {s.node.installed}; Setup installs other Node versions."
                    >
                      Wants Node {s.node.wanted}, gets {s.node.installed}
                    </span>
                  {/if}
                  {#if !s.vhost}
                    <span class="rounded-full bg-warn-dim px-2 py-0.5 text-xs text-warn">no vhost</span>
                  {/if}
                  {#if !s.hosts}
                    <span class="rounded-full bg-warn-dim px-2 py-0.5 text-xs text-warn">not in hosts</span>
                  {/if}
                  {#if s.laravel && s.appUrl !== null && !s.appUrlOk}
                    <span class="inline-flex items-center gap-1.5 rounded-full bg-warn-dim px-2 py-0.5 text-xs text-warn" title="Laravel builds links, redirects and asset URLs from APP_URL">
                      APP_URL is <span class="mono">{s.appUrl || '(empty)'}</span>
                      <button
                        type="button"
                        class="font-semibold underline-offset-2 hover:underline"
                        onclick={() =>
                          attempt('Fix APP_URL', async () => {
                            sites.state = await api.fixAppUrl(s.name);
                            toasts.push('success', `APP_URL set to http://${s.domain} (.env backed up)`);
                          })}
                      >
                        Fix
                      </button>
                    </span>
                  {/if}
                </p>
                <p class="mono truncate text-xs text-faint" title={s.docRoot}>{s.docRoot}</p>
              </div>
              <div class="flex shrink-0 items-center gap-1">
                {#if phpVersions.length > 1}
                  <label class="sr-only" for="php-{s.name}">PHP for {s.domain}</label>
                  <select
                    id="php-{s.name}"
                    class="mono h-control-sm rounded-ctl border bg-card-hi px-1.5 text-xs {s.php ? 'border-accent/60 text-accent' : 'border-line text-muted'}"
                    title={st.webServer === 'nginx' ? 'PHP version for this site only (Nginx runs PHP processes for each version in use)' : 'PHP version for this site only'}
                    disabled={stack.busy || sites.applying}
                    value={s.php ?? ''}
                    onchange={(e) => sites.setPhp(s.name, e.currentTarget.value || null)}
                  >
                    <option value="">PHP {stackPhp ?? '(stack)'} (stack)</option>
                    {#each phpVersions as v (v.folder)}
                      <option value={v.folder}>PHP {v.version}</option>
                    {/each}
                  </select>
                {/if}
                <Button
                  size="sm"
                  variant="ghost"
                  aria-expanded={openProcs === s.name}
                  class={runningProcs(s) ? 'text-ok' : ''}
                  onclick={() => (openProcs = openProcs === s.name ? null : s.name)}
                >
                  {s.procs.length ? `Tools · ${runningProcs(s)}/${s.procs.length} running` : 'Tools'}
                </Button>
                {#if s.logs.length}
                  <Button size="sm" variant="ghost" icon="logs" onclick={() => nav.showLogs(`site:${s.name}`)}>Logs</Button>
                {/if}
                <Button size="sm" variant="ghost" icon="terminal" onclick={() => attempt('Terminal', () => api.openTerminal(s.path))}>
                  Terminal
                </Button>
                <Button size="sm" variant="ghost" icon="folder" onclick={() => attempt('Open folder', () => api.openPath(s.path))}>
                  Folder
                </Button>
                <Button size="sm" icon="external" onclick={() => attempt('Open site', () => api.openSite(s.name))}>Open</Button>
              </div>
            </div>
            {#if openProcs === s.name}
              <SiteProcs site={s} />
            {/if}
          </li>
        {/each}
      </ul>
    {/if}

    {#if st.dirExists && st.broken.length}
      <section class="space-y-2" aria-labelledby="broken-sites">
        <h2 id="broken-sites" class="text-sm font-semibold text-muted">
          Not served: {st.broken.length} broken link{st.broken.length === 1 ? '' : 's'}
        </h2>
        <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card">
          {#each st.broken as b (b.folder)}
            <li class="flex items-start gap-4 px-4 py-3">
              <span class="mt-2 size-2.5 shrink-0 rounded-full bg-danger" title="Broken link"></span>
              <div class="min-w-0 flex-1">
                <p class="flex items-center gap-2">
                  <span class="mono text-lg font-semibold">{b.folder}</span>
                  <span class="rounded-full bg-danger-dim px-2 py-0.5 text-xs text-danger">broken link</span>
                </p>
                <p class="text-sm text-muted">{b.reason}</p>
              </div>
              <Button size="sm" variant="ghost" icon="folder" onclick={() => attempt('Open folder', () => api.openPath(st.dir))}>
                Sites folder
              </Button>
            </li>
          {/each}
        </ul>
      </section>
    {/if}
  </div>
{/if}

<NewSiteDialog open={newSite} onclose={() => (newSite = false)} />
