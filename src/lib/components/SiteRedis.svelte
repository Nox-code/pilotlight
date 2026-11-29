<script lang="ts">
  import { api, errorMessage } from '../api';
  import { actions } from '../stores/actions.svelte';
  import { nav } from '../stores/nav.svelte';
  import { services } from '../stores/services.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { Site, SiteRedis } from '../types';
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';

  interface Props {
    site: Site;
  }
  let { site }: Props = $props();

  let st = $state<SiteRedis | null>(null);
  let busy = $state(false);

  async function load() {
    try {
      st = await api.siteRedis(site.name);
    } catch {
      st = null;
    }
  }
  // again when Redis starts/stops, and after an action (predis installed)
  $effect(() => {
    void services.statusOf('redis')?.state;
    void actions.version;
    void load();
  });

  const uses = $derived(!!st && [st.cache, st.session, st.queue].includes('redis'));
  /** The app has a way to talk to Redis: the extension, or the package. */
  const client = $derived(st ? (st.phpredis ? 'phpredis' : st.predis ? 'predis' : null) : null);
  const clientWrong = $derived(!!st && ((st.client === 'phpredis' && !st.phpredis) || (st.client === 'predis' && !st.predis)));

  async function fix(cache: boolean) {
    busy = true;
    try {
      const r = await api.fixSiteRedis(site.name, cache);
      st = r.state;
      toasts.push('success', r.notes.length ? r.notes.join('. ') : `${site.domain} already uses Pilotlight's Redis`);
    } catch (e) {
      toasts.push('error', `Redis: ${errorMessage(e)}`);
    } finally {
      busy = false;
    }
  }

  async function installPredis() {
    try {
      const offer = (await api.actionOffers({ site: site.name })).find((o) => o.id === 'composer-require-predis');
      if (offer) actions.request(offer, { site: site.name }, site.domain);
      else toasts.push('error', 'The "Install predis" action is not available (hidden on the Actions page?)');
    } catch (e) {
      toasts.push('error', errorMessage(e));
    }
  }
</script>

{#if st && st.hasEnv && (st.installed || uses)}
  <section class="flex flex-col gap-2" aria-label="Redis for {site.domain}">
    <div class="flex flex-wrap items-center gap-2">
      <h3 class="text-xs font-semibold tracking-wide text-muted uppercase">Redis</h3>
      <span class="text-xs text-faint">
        cache {st.cache ?? 'default'} · sessions {st.session ?? 'default'} · queue {st.queue ?? 'default'} · client {st.client}
      </span>
      <span class="flex-1"></span>
      {#if st.installed && st.cache !== 'redis'}
        <Button size="sm" disabled={busy || !client} title={client ? '' : 'Install predis first'} onclick={() => fix(true)}>Use Redis for the cache</Button>
      {/if}
    </div>
    <ul class="flex flex-col gap-1 text-sm">
      {#if !st.installed}
        <li class="flex items-start gap-2">
          <Icon name="alert" size={14} class="mt-0.5 shrink-0 text-accent" />
          <span class="flex-1 text-muted">This app uses Redis, and Pilotlight's Redis is not installed.</span>
          <Button size="sm" onclick={() => nav.go('setup')}>Open Setup</Button>
        </li>
      {:else}
        {#if !client}
          <li class="flex items-start gap-2">
            <Icon name="alert" size={14} class="mt-0.5 shrink-0 text-accent" />
            <span class="flex-1 text-muted">
              Laravel needs a Redis client: the phpredis extension (PHP for Windows does not ship it) or the predis package.
            </span>
            <Button size="sm" onclick={installPredis}>Install predis</Button>
          </li>
        {:else if clientWrong || !st.pointsHere}
          <li class="flex items-start gap-2">
            <Icon name="alert" size={14} class="mt-0.5 shrink-0 text-accent" />
            <span class="flex-1 text-muted">
              {clientWrong ? `REDIS_CLIENT is ${st.client}, which this site cannot use; ${client} is there.` : `REDIS_HOST / REDIS_PORT point somewhere other than Pilotlight's Redis (port ${st.port}).`}
            </span>
            <Button size="sm" disabled={busy} onclick={() => fix(false)}>Fix .env</Button>
          </li>
        {/if}
        {#if !st.running && (uses || st.cache === 'redis')}
          <li class="flex items-start gap-2">
            <Icon name="alert" size={14} class="mt-0.5 shrink-0 text-accent" />
            <span class="flex-1 text-muted">Redis is stopped, and this app uses it.</span>
            <Button size="sm" icon="play" onclick={() => services.start('redis')}>Start Redis</Button>
          </li>
        {:else if uses && client && !clientWrong && st.pointsHere}
          <li class="flex items-center gap-2 text-muted"><Icon name="check" size={14} class="text-ok" />Uses Pilotlight's Redis on port {st.port} through {st.client}.</li>
        {/if}
      {/if}
    </ul>
  </section>
  <div class="border-t border-line"></div>
{/if}
