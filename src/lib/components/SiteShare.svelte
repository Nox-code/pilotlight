<script lang="ts">
  import { api, errorMessage } from '../api';
  import { nav } from '../stores/nav.svelte';
  import { services } from '../stores/services.svelte';
  import { shares } from '../stores/shares.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { ShareCheck, ShareProvider, Site } from '../types';
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';

  interface Props {
    site: Site;
  }
  let { site }: Props = $props();

  const st = $derived(shares.state);
  const share = $derived(shares.of(site.name));
  const live = $derived(shares.live(site.name));
  /** Cloudflare when it is there (no account), else ngrok when that is. */
  let provider = $state<ShareProvider>('cloudflared');
  let picked = false;
  $effect(() => {
    if (!picked && st) provider = st.cloudflared || !st.ngrok ? 'cloudflared' : 'ngrok';
  });

  // the tunnel crashed or stopped outside this panel: read the shares again
  $effect(() => {
    void services.statusOf(`share:${site.name}`)?.state;
    void shares.refresh();
  });

  let checks = $state<ShareCheck[] | null>(null);
  let checking = $state(false);
  let busy = $state(false);
  async function check() {
    checking = true;
    try {
      checks = await api.shareChecks(site.name, provider);
    } catch (e) {
      checks = null;
      toasts.push('error', `Share checks: ${errorMessage(e)}`);
    } finally {
      checking = false;
    }
  }
  $effect(() => {
    void provider;
    if (!live) void check();
  });
  const blocked = $derived((checks ?? []).some((c) => c.level === 'fail'));
  const shown = $derived((checks ?? []).filter((c) => c.level !== 'ok' || c.id === 'answers'));

  async function start() {
    busy = true;
    if (await shares.start(site.name, provider)) checks = null;
    busy = false;
  }
  async function stop() {
    busy = true;
    await shares.stop(site.name);
    busy = false;
    void check();
  }
  async function fix(c: ShareCheck) {
    if (c.fix !== 'trustProxies') return;
    busy = true;
    try {
      const what = await api.fixShareTrustProxies(site.name);
      toasts.push('success', `Laravel trusts the tunnel: ${what}`);
      await check();
    } catch (e) {
      toasts.push('error', `Trust the tunnel: ${errorMessage(e)}`);
    } finally {
      busy = false;
    }
  }

  let qr = $state<string | null>(null);
  let showQr = $state(false);
  $effect(() => {
    const url = live?.url;
    qr = null;
    if (!url) return;
    let stale = false;
    api.qrSvg(url).then((s) => {
      if (!stale) qr = s;
    });
    return () => (stale = true);
  });

  async function copy(url: string) {
    try {
      await navigator.clipboard.writeText(url);
      toasts.push('success', 'Copied the public address');
    } catch {
      toasts.push('error', 'Could not copy to the clipboard');
    }
  }

  const tone: Record<ShareCheck['level'], string> = { ok: 'text-ok', warn: 'text-accent', fail: 'text-danger' };
  const iconOf: Record<ShareCheck['level'], 'check' | 'alert' | 'x'> = { ok: 'check', warn: 'alert', fail: 'x' };
</script>

<section class="flex flex-col gap-2" aria-label="Share {site.domain}">
  <div class="flex flex-wrap items-center gap-2">
    <h3 class="text-xs font-semibold tracking-wide text-muted uppercase">Share on the internet</h3>
    <span class="flex-1"></span>
    {#if live}
      <span class="text-xs text-muted">{live.label}</span>
      <Button size="sm" variant="ghost" icon="logs" onclick={() => nav.showLogs('share', live.log.id)}>Output</Button>
      <Button size="sm" icon="stop" disabled={busy} onclick={stop}>Stop sharing</Button>
    {:else}
      {#if st?.ngrok}
        <label class="sr-only" for="share-provider-{site.name}">Tunnel</label>
        <select
          id="share-provider-{site.name}"
          class="h-7 rounded-ctl border border-line bg-card-hi px-1.5 text-xs"
          bind:value={provider}
          onchange={() => (picked = true)}
        >
          <option value="cloudflared">Cloudflare quick tunnel</option>
          <option value="ngrok">ngrok</option>
        </select>
      {/if}
      <Button size="sm" variant="ghost" icon="restart" disabled={checking} onclick={check}>Check again</Button>
      <Button size="sm" variant="primary" icon="external" disabled={busy || checking || blocked || checks === null} onclick={start}>
        {busy ? 'Starting...' : 'Share'}
      </Button>
    {/if}
  </div>

  {#if live}
    {#if live.url && live.ready}
      <div class="flex flex-wrap items-center gap-3 rounded-ctl border border-ok/40 bg-ok/5 px-3 py-2">
        <span class="size-2 shrink-0 rounded-full bg-ok"></span>
        <a class="mono min-w-0 flex-1 truncate text-sm text-fg hover:underline" href={live.url} target="_blank" rel="noreferrer">{live.url}</a>
        <Button size="sm" variant="ghost" onclick={() => copy(live.url!)}>Copy</Button>
        <Button size="sm" variant="ghost" onclick={() => (showQr = !showQr)}>{showQr ? 'Hide QR code' : 'QR code'}</Button>
      </div>
      {#if showQr && qr}
        <div class="w-44 self-start rounded-ctl bg-white p-1" role="img" aria-label="QR code for {live.url}">
          <!-- eslint-disable-next-line svelte/no-at-html-tags -- SVG made by Pilotlight's own QR encoder from the URL -->
          {@html qr}
        </div>
      {/if}
      <p class="text-xs text-muted">
        Anyone with this address can open {site.domain} while it is shared. A new address can take a minute to reach every DNS: if a
        browser says it cannot find it, wait and reload. It changes every time you share, and stops when Pilotlight quits.
      </p>
    {:else if live.error}
      <p class="flex items-start gap-2 text-sm text-danger"><Icon name="alert" size={14} class="mt-0.5" />{live.error}</p>
    {:else}
      <p class="text-sm text-muted" role="status">{live.url ? 'Connecting the tunnel...' : 'Opening the tunnel...'}</p>
    {/if}
  {:else}
    {#if share?.state === 'crashed'}
      <p class="flex items-start gap-2 text-sm text-danger"><Icon name="alert" size={14} class="mt-0.5" />The tunnel stopped: {share.error ?? 'see its output'}</p>
    {/if}
    {#if checks === null}
      <p class="text-sm text-muted" role="status">{checking ? 'Checking...' : ''}</p>
    {:else}
      <ul class="flex flex-col gap-1">
        {#each shown as c (c.id)}
          <li class="flex items-start gap-2 text-sm">
            <Icon name={iconOf[c.level]} size={14} class="mt-0.5 shrink-0 {tone[c.level]}" />
            <span class="min-w-0 flex-1"><span class="font-medium">{c.label}</span> <span class="text-muted">{c.detail}</span></span>
            {#if c.fix}<Button size="sm" disabled={busy} onclick={() => fix(c)}>Fix</Button>{/if}
            {#if c.id === 'tool' && c.level === 'fail' && provider === 'cloudflared'}<Button size="sm" onclick={() => nav.go('setup')}>Open Setup</Button>{/if}
            {#if c.id === 'token' && c.level === 'fail'}<Button size="sm" onclick={() => nav.go('settings')}>Open Settings</Button>{/if}
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>
