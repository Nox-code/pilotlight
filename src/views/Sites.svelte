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
  import { sites } from '../lib/stores/sites.svelte';
  import { stack } from '../lib/stores/stack.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { Site } from '../lib/types';

  let filter = $state('');
  let openProcs = $state<string | null>(null);
  let newSite = $state(false);
  const runningProcs = (s: Site) =>
    s.procs.filter((p) => ['running', 'starting'].includes(services.statusOf(p.key)?.state ?? 'stopped')).length;

  onMount(() => {
    void sites.refresh();
    if (php.state === null) void php.refresh();
  });

  const phpVersions = $derived((php.state?.versions ?? []).filter((v) => v.hasCgi));
  const stackPhp = $derived(php.state?.versions.find((v) => v.folder === php.state?.selected)?.version ?? null);

  const st = $derived(sites.state);
  const shown = $derived((st?.sites ?? []).filter((s) => s.name.includes(filter.trim().toLowerCase())));
  const apacheUp = $derived(services.statusOf('apache')?.state === 'running');
  const needsInclude = $derived(!!st?.include && !st.include.included && (st?.sites.length ?? 0) > 0);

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
          <span class="text-sm text-accent">On, but Windows does not trust Kiln's certificate yet</span>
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
        Sites are served by Apache, and no Apache service is configured.
      </p>
    {/if}
    {#if st.hostsMissing.length > 0}
      <p class="text-sm text-muted">
        Apply adds {st.hostsMissing.length} name{st.hostsMissing.length === 1 ? '' : 's'} to the Windows hosts file, in a
        block Kiln manages. Windows asks for administrator permission once.
      </p>
    {/if}
    {#if needsInclude}
      <p class="text-sm text-muted">
        Apply also adds one <span class="mono">IncludeOptional</span> line to
        <span class="mono">{st.include?.mainConfig ?? 'httpd.conf'}</span> (backed up first) so Apache loads
        <span class="mono">{st.vhostDir}</span>.
      </p>
    {/if}
    {#if st.pending > 0 && !apacheUp && services.statusOf('apache')}
      <p class="text-sm text-muted">Apache is stopped; the new sites work once it starts.</p>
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
          class="h-9 w-60 rounded-ctl border border-line bg-card px-3 text-fg placeholder:text-faint"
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
            <div class="flex items-center gap-4 px-4 py-3">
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
                  {#if !s.vhost}
                    <span class="rounded-full bg-accent-dim px-2 py-0.5 text-xs text-accent">no vhost</span>
                  {/if}
                  {#if !s.hosts}
                    <span class="rounded-full bg-accent-dim px-2 py-0.5 text-xs text-accent">not in hosts</span>
                  {/if}
                  {#if s.laravel && s.appUrl !== null && !s.appUrlOk}
                    <span class="inline-flex items-center gap-1.5 rounded-full bg-accent-dim px-2 py-0.5 text-xs text-accent" title="Laravel builds links, redirects and asset URLs from APP_URL">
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
                    class="mono h-7 rounded-ctl border bg-card-hi px-1.5 text-xs {s.php ? 'border-accent/60 text-accent' : 'border-line text-muted'}"
                    title="PHP version for this site only"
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
  </div>
{/if}

<NewSiteDialog open={newSite} onclose={() => (newSite = false)} />
