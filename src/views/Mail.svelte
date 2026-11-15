<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage } from '../lib/api';
  import Button from '../lib/components/Button.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import { relTime } from '../lib/format';
  import { mail } from '../lib/stores/mail.svelte';
  import { nav } from '../lib/stores/nav.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { MailFixReport, MailState } from '../lib/types';

  let st = $state<MailState | null>(null);
  let loadError = $state<string | null>(null);
  let loading = $state(false);
  let busy = $state<string | null>(null);

  async function refresh() {
    loading = true;
    try {
      st = await api.mailState();
      loadError = null;
      mail.unread = st.mailpit.unread;
    } catch (e) {
      loadError = errorMessage(e);
    } finally {
      loading = false;
    }
  }

  onMount(() => {
    void refresh();
    // keep the counts and recent list fresh while the page is open
    const t = setInterval(() => {
      if (busy === null) void refresh();
    }, 10_000);
    return () => clearInterval(t);
  });

  // Mailpit started or stopped elsewhere (Dashboard, tray): look again
  const svcState = $derived(services.statusOf('mailpit')?.state);
  $effect(() => {
    if (svcState && st && svcState !== st.mailpit.state && (svcState === 'running' || svcState === 'stopped')) void refresh();
  });

  async function fix(id: string, label: string, run: () => Promise<MailFixReport>) {
    busy = id;
    try {
      const r = await run();
      st = r.state;
      toasts.push('success', r.notes.length ? r.notes.join('. ') : 'Nothing needed changing');
    } catch (e) {
      toasts.push('error', `${label}: ${errorMessage(e)}`);
    } finally {
      busy = null;
    }
  }

  async function open(url: string) {
    try {
      await api.openPath(url);
    } catch (e) {
      toasts.push('error', `Open inbox: ${errorMessage(e)}`);
    }
  }

  const mp = $derived(st?.mailpit ?? null);
  const running = $derived(mp?.state === 'running');
  const phpToFix = $derived((st?.php ?? []).filter((p) => p.hasIni && !p.ok));
</script>

{#if st === null && loadError}
  <EmptyState icon="mail" title="Could not check mail">
    <p>{loadError}</p>
    <div class="mt-3"><Button onclick={refresh}>Try again</Button></div>
  </EmptyState>
{:else if st === null || mp === null}
  <p class="text-muted" role="status">Checking mail...</p>
{:else}
  <div class="mx-auto flex max-w-5xl flex-col gap-4">
    <section class="flex flex-wrap items-center gap-x-4 gap-y-3 rounded-panel border border-line bg-card px-4 py-3" aria-label="Mailpit">
      <span class="size-2.5 shrink-0 rounded-full {running ? 'bg-ok' : mp.installed ? 'bg-faint' : 'bg-danger'}"></span>
      <div class="min-w-0 flex-1">
        <p class="font-medium">Mailpit</p>
        <p class="text-sm text-muted">
          {#if !mp.installed}
            Not installed. It catches the mail your sites send, so nothing reaches real inboxes.
          {:else if !running}
            Stopped. Mail sent now fails, so start it before testing anything that emails.
          {:else if mp.total === null}
            Running, but its API did not answer.
          {:else}
            {mp.unread} unread of {mp.total} · catching SMTP on 127.0.0.1:{mp.smtpPort}
          {/if}
        </p>
      </div>
      {#if !mp.installed}
        <Button variant="primary" icon="download" onclick={() => nav.go('setup')}>Install on Setup</Button>
      {:else if !running}
        <Button variant="primary" icon="play" disabled={mp.state === 'starting'} onclick={() => services.start('mailpit').then(refresh)}>Start Mailpit</Button>
      {:else}
        <Button variant="primary" icon="external" onclick={() => open(mp.inboxUrl)}>Open inbox</Button>
      {/if}
      <Button variant="ghost" icon="restart" disabled={loading} onclick={refresh}>Refresh</Button>
    </section>

    {#if running && mp.recent.length}
      <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card" aria-label="Recent mail">
        {#each mp.recent as m (m.id)}
          <li>
            <button
              type="button"
              class="flex w-full items-center gap-3 px-4 py-2 text-left transition-colors duration-150 hover:bg-card-hi"
              onclick={() => open(`${mp.inboxUrl}view/${m.id}`)}
            >
              <span class="size-2 shrink-0 rounded-full {m.read ? 'bg-transparent' : 'bg-accent'}" title={m.read ? 'Read' : 'Unread'}></span>
              <span class="w-40 shrink-0 truncate text-sm {m.read ? 'text-muted' : 'font-semibold'}">{m.from || '(no sender)'}</span>
              <span class="min-w-0 flex-1 truncate text-sm {m.read ? 'text-muted' : ''}">{m.subject || '(no subject)'}</span>
              <span class="hidden w-40 shrink-0 truncate text-xs text-faint md:inline">to {m.to}</span>
              <span class="w-20 shrink-0 text-right text-xs text-faint">{relTime(Date.parse(m.created))}</span>
            </button>
          </li>
        {/each}
      </ul>
    {:else if running && mp.total === 0}
      <p class="text-sm text-muted">The inbox is empty. Mail your sites send shows up here.</p>
    {/if}

    <section class="flex flex-col gap-2" aria-label="PHP mail()">
      <div class="flex items-center gap-3">
        <h2 class="font-medium">PHP's mail()</h2>
        <span class="flex-1 text-sm text-muted">The php.ini setting plain PHP and WordPress use.</span>
        {#if phpToFix.length > 1}
          <Button size="sm" disabled={busy !== null} onclick={() => fix('php:all', 'php.ini', () => api.fixPhpMail([]))}>
            {busy === 'php:all' ? 'Fixing...' : `Send all ${phpToFix.length} to Mailpit`}
          </Button>
        {/if}
      </div>
      {#if st.php.length === 0}
        <p class="text-sm text-muted">No PHP installed yet.</p>
      {:else}
        <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card">
          {#each st.php as p (p.folder)}
            <li class="flex items-center gap-3 px-4 py-2.5">
              <span class={p.ok ? 'text-ok' : 'text-accent'}><Icon name={p.ok ? 'check' : 'alert'} size={14} /></span>
              <span class="w-28 shrink-0 font-medium">PHP {p.version}</span>
              {#if p.stack}<span class="rounded-full bg-card-hi px-2 py-0.5 text-xs text-muted">stack</span>{/if}
              <span class="min-w-0 flex-1 truncate text-sm text-muted" title={p.folder}>mail() {p.route}</span>
              {#if !p.hasIni}
                <Button size="sm" variant="ghost" onclick={() => nav.go('php')}>PHP page</Button>
              {:else if !p.ok}
                <Button size="sm" disabled={busy !== null} onclick={() => fix(`php:${p.folder}`, `PHP ${p.version}`, () => api.fixPhpMail([p.folder]))}>
                  {busy === `php:${p.folder}` ? 'Fixing...' : 'Send to Mailpit'}
                </Button>
              {/if}
            </li>
          {/each}
        </ul>
        {#if phpToFix.length}
          <p class="text-xs text-faint">
            Sets SMTP and smtp_port in php.ini and comments out sendmail_path (each file is backed up first). The web
            server restarts if it is running.
          </p>
        {/if}
      {/if}
    </section>

    <section class="flex flex-col gap-2" aria-label="Sites">
      <div class="flex items-center gap-3">
        <h2 class="font-medium">Sites</h2>
        <span class="flex-1 text-sm text-muted">MAIL_* in each Laravel site's .env.</span>
      </div>
      {#if st.sites.length === 0}
        <p class="text-sm text-muted">No Laravel sites with a .env. New Laravel sites are pointed at Mailpit when it is installed.</p>
      {:else}
        <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card">
          {#each st.sites as s (s.site)}
            <li class="flex items-center gap-3 px-4 py-2.5">
              <span class={s.ok ? 'text-ok' : 'text-accent'}><Icon name={s.ok ? 'check' : 'alert'} size={14} /></span>
              <span class="w-48 shrink-0 truncate font-medium">{s.domain}</span>
              <span class="min-w-0 flex-1 truncate text-sm text-muted">
                {#if s.mailer}<span class="mono">MAIL_MAILER={s.mailer}</span> ·{/if}
                {s.detail}
              </span>
              {#if !s.ok}
                <Button size="sm" disabled={busy !== null} onclick={() => fix(`site:${s.site}`, s.domain, () => api.fixSiteMail(s.site))}>
                  {busy === `site:${s.site}` ? 'Pointing...' : 'Point at Mailpit'}
                </Button>
              {/if}
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  </div>
{/if}
