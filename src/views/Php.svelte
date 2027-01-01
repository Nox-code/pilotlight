<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage } from '../lib/api';
  import Button from '../lib/components/Button.svelte';
  import Dialog from '../lib/components/Dialog.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import PhpIniPanel from '../lib/components/PhpIniPanel.svelte';
  import PhpPoolPanel from '../lib/components/PhpPoolPanel.svelte';
  import PhpStepper from '../lib/components/PhpStepper.svelte';
  import { monitor } from '../lib/stores/monitor.svelte';
  import { php, phpDrift } from '../lib/stores/php.svelte';
  import { stack } from '../lib/stores/stack.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { ApacheIncludeStatus, Mode } from '../lib/types';

  let mode = $state<Mode | null>(null);
  let include = $state<ApacheIncludeStatus | null>(null);
  let addingInclude = $state(false);
  let includeAsk = $state(false);
  let fcgidAsk = $state(false);
  let usingFcgid = $state(false);
  let openIni = $state<string | null>(null);
  const laragonRunning = $derived(monitor.latest?.laragonRunning ?? false);

  const drift = $derived(php.state ? phpDrift(php.state) : []);
  const showProgress = $derived(php.switching || php.report !== null || php.error !== null);
  const errorText = $derived(typeof php.error === 'string' ? php.error : (php.error?.message ?? ''));

  onMount(() => {
    php.init();
    void php.refresh();
    api.getConfig().then(
      async (c) => {
        mode = c.mode;
        if (c.mode === 'standalone') {
          try {
            include = await api.apacheIncludeStatus();
          } catch {
            include = null;
          }
        }
      },
      () => (mode = null),
    );
  });

  async function addInclude() {
    addingInclude = true;
    try {
      include = await api.ensureApacheInclude();
      toasts.push('success', 'Include line added to the Apache config.');
    } catch (e) {
      toasts.push('error', `Add Include line: ${errorMessage(e)}`);
    } finally {
      addingInclude = false;
      includeAsk = false;
    }
  }

  async function useFcgid() {
    usingFcgid = true;
    try {
      php.state = await api.apacheUseFcgid();
      toasts.push('success', 'Apache now runs PHP through mod_fcgid.');
    } catch (e) {
      toasts.push('error', `Use mod_fcgid: ${errorMessage(e)}`);
    } finally {
      usingFcgid = false;
      fcgidAsk = false;
    }
  }
</script>

{#if php.state === null && php.loadError}
  <EmptyState icon="php" title="Could not read PHP versions">
    <p>{php.loadError}</p>
    <div class="mt-3"><Button onclick={() => php.refresh()}>Try again</Button></div>
  </EmptyState>
{:else if php.state === null}
  <p class="text-muted" role="status">Loading PHP versions...</p>
{:else}
  {const st = $derived(php.state)}
  <div class="mx-auto flex max-w-3xl flex-col gap-5">
    {#if mode === 'standalone' && include && !include.included}
      <div class="flex items-center justify-between gap-4 rounded-panel border border-warn/40 bg-warn-dim px-4 py-3">
        <p class="text-fg">
          Apache does not load Pilotlight's PHP settings yet. Add one Include line to
          <span class="mono break-all select-text">{include.mainConfig ?? 'the Apache config'}</span>.
        </p>
        <Button variant="primary" disabled={addingInclude || !include.mainConfig} onclick={() => (includeAsk = true)}>Add Include line</Button>
      </div>
    {/if}

    {#if st.apacheModPhp}
      {const m = $derived(st.apacheModPhp)}
      <div
        class="rounded-panel border px-4 py-3 {m.loadable ? 'border-warn/40 bg-warn-dim' : 'border-danger/50 bg-danger-dim'}"
        role="alert"
      >
        <p class="flex items-center gap-2 font-semibold {m.loadable ? 'text-warn' : 'text-danger'}">
          <Icon name="alert" size={16} /> Apache runs PHP through mod_php
        </p>
        <p class="mt-1.5 text-fg">
          Laragon's Apache loads <span class="mono">{m.folder ?? 'PHP'}</span> through
          <span class="mono">mod_php.conf</span>. Switching PHP here doesn't change what Apache serves, and sites pinned
          to another PHP get that one too. mod_php also needs a thread-safe PHP build, and Setup installs the
          non-thread-safe ones.
        </p>
        {#if !m.loadable}
          <p class="mt-1.5 text-danger">
            {m.folder ?? 'The PHP it names'} is missing or has no <span class="mono">php8apache2_4.dll</span>, so Apache
            can't start.
          </p>
        {/if}
        <div class="mt-2 flex items-center justify-between gap-4">
          <p class="text-muted">mod_fcgid follows the PHP you pick here, and each site's own PHP.</p>
          <Button
            variant="primary"
            disabled={!m.fcgidConf || usingFcgid || stack.busy}
            title={m.fcgidConf ? undefined : "Laragon's fcgid.conf is missing"}
            onclick={() => (fcgidAsk = true)}>Use mod_fcgid</Button
          >
        </div>
      </div>
    {/if}

    {#if drift.length}
      <div class="rounded-panel border border-warn/40 bg-warn-dim px-4 py-3" role="alert">
        <p class="flex items-center gap-2 font-semibold text-warn"><Icon name="alert" size={16} /> PHP sources disagree</p>
        <ul class="mt-1.5 list-disc pl-6 text-fg">
          {#each drift as d, i (i)}<li>{d}</li>{/each}
        </ul>
        <p class="mt-1.5 text-muted">Switching to a version again brings them back in step.</p>
      </div>
    {/if}

    {#if st.versions.length === 0}
      <EmptyState icon="php" title="No PHP versions found">
        Put PHP folders in <span class="mono">bin\php</span> under your stack root, then reload.
        <div class="mt-3"><Button onclick={() => php.refresh()}>Reload</Button></div>
      </EmptyState>
    {:else}
      <section aria-labelledby="php-versions">
        <h2 id="php-versions" class="mb-2 text-lg">Versions</h2>
        <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card">
          {#each st.versions as v (v.folder)}
            {const isActive = $derived(v.folder === st.selected)}
            <li class={isActive ? 'bg-card-hi' : ''}>
              <div class="flex items-center gap-4 px-4 py-3">
                <span class="w-1 self-stretch rounded-full {isActive ? 'bg-accent' : 'bg-transparent'}"></span>
                <div class="min-w-0 flex-1">
                  <p class="flex items-center gap-2">
                    <span class="text-lg font-semibold">PHP {v.version}</span>
                    {#if isActive}
                      <span class="rounded-full bg-accent-dim px-2 py-0.5 text-xs text-accent">Active</span>
                    {/if}
                    {#if !v.hasIni}
                      <span class="rounded-full bg-warn-dim px-2 py-0.5 text-xs text-warn" title="PHP runs without extensions">
                        No php.ini
                      </span>
                    {/if}
                    {#if !v.hasCgi}
                      <span class="rounded-full bg-danger-dim px-2 py-0.5 text-xs text-danger" title="php-cgi.exe is missing">
                        No php-cgi
                      </span>
                    {/if}
                  </p>
                  <p class="mono truncate text-xs text-faint" title={v.path}>{v.folder}</p>
                </div>
                <Button
                  variant="ghost"
                  size="sm"
                  aria-expanded={openIni === v.folder}
                  onclick={() => (openIni = openIni === v.folder ? null : v.folder)}
                >
                  {v.hasIni ? 'Extensions' : 'Set up php.ini'}
                </Button>
                <Button
                  variant={isActive ? 'ghost' : 'secondary'}
                  disabled={isActive || stack.busy || !v.hasCgi || laragonRunning}
                  title={!v.hasCgi ? 'php-cgi.exe is missing' : laragonRunning ? 'Close Laragon first' : undefined}
                  onclick={() => php.requestSwitch(v.folder)}
                >
                  {isActive ? 'In use' : 'Switch'}
                </Button>
              </div>
              {#if openIni === v.folder}
                <PhpIniPanel folder={v.folder} active={isActive} />
              {/if}
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    {#if showProgress}
      <section
        class="rounded-panel border bg-card p-4 {php.error ? 'border-danger/50' : 'border-line'}"
        aria-labelledby="php-switch"
        aria-live="polite"
      >
        <h2 id="php-switch" class="mb-3 text-lg">
          {php.switching ? `Switching to ${php.target ?? 'PHP'}` : php.error ? 'Switch failed' : `Switched to ${php.report?.to ?? ''}`}
        </h2>
        <PhpStepper />
        {#if php.error}
          <p class="mt-3 text-danger" role="alert">{errorText}</p>
        {/if}
        {#if php.report}
          {const r = $derived(php.report)}
          <dl class="mt-4 grid grid-cols-[8rem_1fr] gap-x-4 gap-y-1.5 border-t border-line pt-3 text-sm">
            <dt class="text-muted">From</dt>
            <dd class="mono">{r.from ?? 'none'}</dd>
            <dt class="text-muted">To</dt>
            <dd class="mono">{r.to}</dd>
            <dt class="text-muted">PATH entry</dt>
            <dd class="mono break-all select-text">{r.pathAdded}</dd>
            {#if r.pathRemoved.length}
              <dt class="text-muted">PATH removed</dt>
              <dd class="mono break-all select-text">{r.pathRemoved.join('; ')}</dd>
            {/if}
            {#if r.stopped.length}
              <dt class="text-muted">Stopped</dt>
              <dd>{r.stopped.join(', ')}</dd>
            {/if}
            {#if r.killed.length}
              <dt class="text-muted">Killed</dt>
              <dd>{r.killed.map((p) => `${p.name} (${p.pid})`).join(', ')}</dd>
            {/if}
            {#if r.restarted.length}
              <dt class="text-muted">Restarted</dt>
              <dd>{r.restarted.join(', ')}</dd>
            {/if}
            {#if r.backups.length}
              <dt class="text-muted">Backups</dt>
              <dd class="mono text-xs break-all select-text">{r.backups.join('; ')}</dd>
            {/if}
          </dl>
          {#each r.warnings as w, i (i)}
            <p class="mt-2 flex items-start gap-2 text-warn"><Icon name="alert" size={15} /> {w}</p>
          {/each}
        {/if}
        {#if !php.switching}
          <div class="mt-3 flex justify-end"><Button variant="ghost" onclick={() => php.dismissResult()}>Dismiss</Button></div>
        {/if}
      </section>
    {/if}

    {#if st.versions.length}
      <PhpPoolPanel />
    {/if}

    <section aria-labelledby="php-sources">
      <h2 id="php-sources" class="mb-2 text-lg">Where PHP is set</h2>
      <dl class="grid grid-cols-[10rem_1fr] gap-x-4 gap-y-1.5 rounded-panel border border-line bg-sidebar p-4 text-sm">
        <dt class="text-muted">Pilotlight selection</dt>
        <dd class="mono">{st.selected ?? 'none'}</dd>
        {#if mode === 'laragon' || st.iniVersion !== null}
          <dt class="text-muted">laragon.ini</dt>
          <dd class="mono">{st.iniVersion ?? 'not set'}</dd>
        {/if}
        {#each st.hookVersions as h (h.file)}
          <dt class="min-w-0 truncate text-muted" title={h.file}>{h.file}</dt>
          <dd class="mono">{h.version ?? 'not set'}</dd>
        {/each}
        <dt class="text-muted">PATH</dt>
        <dd class="mono">{st.pathVersions.length ? st.pathVersions.join(', ') : 'no PHP entry'}</dd>
      </dl>
      <p class="mt-3 text-muted">
        Open a new terminal to see the change in <span class="mono">php -v</span>. Terminals that are already open
        keep the old PATH, and VS Code needs a restart.
      </p>
    </section>
  </div>
{/if}

<Dialog open={fcgidAsk} title="Use mod_fcgid" onclose={() => (fcgidAsk = false)} width="36rem">
  <p>Pilotlight will:</p>
  <ul class="mt-3 list-disc space-y-1.5 pl-6 text-fg">
    <li>
      Point <span class="mono break-all">{php.state?.apacheModPhp?.fcgidConf}</span> at
      <span class="mono">{php.state?.selected}</span>.
    </li>
    <li>
      Replace the Include of <span class="mono">mod_php.conf</span> in
      <span class="mono break-all">{php.state?.apacheModPhp?.mainConfig}</span> with one of
      <span class="mono">fcgid.conf</span>.
    </li>
    <li>Check the result with <span class="mono">httpd -t</span>. If Apache rejects it, both files are put back.</li>
    <li>Restart Apache if it is running.</li>
  </ul>
  <p class="mt-3 text-muted">Backups of both files are kept. Switching PHP from Laragon's own menu may move it back to mod_php.</p>
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (fcgidAsk = false)}>Cancel</Button>
    <Button variant="primary" disabled={usingFcgid} onclick={useFcgid}>Use mod_fcgid</Button>
  {/snippet}
</Dialog>

<Dialog open={includeAsk} title="Add Include line" onclose={() => (includeAsk = false)}>
  <p>
    Pilotlight will add an <code>Include</code> line for <span class="mono break-all">{include?.includePath}</span> to
    <span class="mono break-all">{include?.mainConfig}</span>.
  </p>
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (includeAsk = false)}>Cancel</Button>
    <Button variant="primary" disabled={addingInclude || !include?.mainConfig} onclick={addInclude}>
      Add Include line
    </Button>
  {/snippet}
</Dialog>
