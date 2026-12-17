<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage } from '../lib/api';
  import Button from '../lib/components/Button.svelte';
  import Dialog from '../lib/components/Dialog.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import { relTime } from '../lib/format';
  import { nav } from '../lib/stores/nav.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import type { CertAddReport, CertificatesState, CustomCert } from '../lib/types';

  let st = $state<CertificatesState | null>(null);
  let loadError = $state<string | null>(null);
  let busy = $state<string | null>(null);
  let pasting = $state(false);
  let pem = $state('');
  let removing = $state<CustomCert | null>(null);

  async function refresh() {
    try {
      st = await api.certificatesState();
      loadError = null;
    } catch (e) {
      loadError = errorMessage(e);
    }
  }

  onMount(() => void refresh());

  async function act<T>(what: string, run: () => Promise<T>): Promise<T | null> {
    busy = what;
    try {
      return await run();
    } catch (e) {
      toasts.push('error', errorMessage(e));
      return null;
    } finally {
      busy = null;
    }
  }

  function report(r: CertAddReport) {
    st = r.state;
    if (r.added.length) toasts.push('success', `Added ${r.added.join(', ')}. PHP picks it up on its next request.`);
    for (const s of r.skipped) toasts.push('info', s);
  }

  async function checkNow() {
    const r = await act('check', () => api.checkCacert(true));
    if (r) toasts.push(r.backup ? 'success' : 'info', r.backup ? `${r.message} The old file is backed up at ${r.backup}.` : (r.message ?? 'Checked.'));
    await refresh();
  }

  async function addFile() {
    const r = await act('file', () => api.addCertificateFile());
    if (r) report(r);
  }

  async function addPasted() {
    const r = await act('paste', () => api.addCertificateText(pem));
    if (r) {
      report(r);
      if (r.added.length) {
        pem = '';
        pasting = false;
      }
    }
  }

  async function addSiteCa() {
    const r = await act('site-ca', () => api.addSiteCaToBundle());
    if (r) {
      st = r;
      toasts.push('success', 'PHP now trusts your sites’ HTTPS certificates.');
    }
  }

  async function confirmRemove() {
    if (!removing) return;
    const c = removing;
    const r = await act('remove', () => api.removeCertificate(c.file));
    if (r) {
      st = r;
      toasts.push('success', `Removed ${c.file}.`);
    }
    removing = null;
  }

  const date = (secs: number) => new Date(secs * 1000).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
  const shortFp = (fp: string) => fp.split(':').slice(0, 8).join(':');
</script>

{#if !st && loadError}
  <p class="text-danger" role="alert">Could not read the CA bundle: {loadError}</p>
  <div class="mt-3"><Button onclick={refresh}>Try again</Button></div>
{:else if !st}
  <p class="text-muted" role="status">Reading the CA bundle...</p>
{:else if !st.rootValid}
  <EmptyState icon="shield" title="No stack folder yet">
    PHP’s CA bundle lives in the stack folder. Create one on the Setup page first.
    <div class="mt-4"><Button variant="primary" onclick={() => nav.go('setup')}>Open Setup</Button></div>
  </EmptyState>
{:else if !st.exists}
  <EmptyState icon="shield" title="No CA bundle yet">
    Installing PHP from Setup fetches the CA bundle PHP uses for HTTPS requests. Add your own certificates here once it’s there.
    <div class="mt-4"><Button variant="primary" onclick={() => nav.go('setup')}>Open Setup</Button></div>
  </EmptyState>
{:else}
  <div class="mx-auto flex max-w-3xl flex-col gap-6">
    <section class="rounded-panel border border-line bg-card p-5" aria-labelledby="bundle-h">
      <div class="flex flex-wrap items-start justify-between gap-4">
        <div class="min-w-0">
          <h2 id="bundle-h" class="text-lg font-semibold">PHP’s CA bundle</h2>
          <p class="mono mt-0.5 truncate text-sm text-faint select-text" title={st.path}>{st.path}</p>
        </div>
        <Button size="sm" variant="ghost" icon="restart" disabled={busy !== null} onclick={checkNow}>{busy === 'check' ? 'Checking...' : 'Check curl.se now'}</Button>
      </div>
      <dl class="mt-4 grid grid-cols-[auto_1fr] gap-x-6 gap-y-1.5 text-sm">
        <dt class="text-muted">Certificates</dt>
        <dd><span class="font-semibold">{st.total}</span> <span class="text-muted">({st.upstreamCount} from curl.se, {st.custom.length} added by you)</span></dd>
        <dt class="text-muted">curl.se’s copy</dt>
        <dd>{st.upstreamDate ? `Mozilla data as of ${st.upstreamDate}` : 'Date unknown'}</dd>
        <dt class="text-muted">Last checked</dt>
        <dd>{st.checkedAt ? `${relTime(st.checkedAt * 1000)}, then monthly` : 'Not checked yet; Pilotlight checks monthly'}</dd>
      </dl>
      <p class="mt-3 text-sm text-muted">
        PHP’s curl and OpenSSL use this file for HTTPS (php.ini’s <span class="mono">curl.cainfo</span> and <span class="mono">openssl.cafile</span>). Pilotlight
        builds it from curl.se’s copy plus the certificates below, so updates from curl.se keep yours.
      </p>
    </section>

    {#if st.siteCa}
      <section class="flex flex-wrap items-center gap-4 rounded-panel border border-line bg-card p-5" aria-labelledby="siteca-h">
        <span class="flex size-9 shrink-0 items-center justify-center rounded-full {st.siteCaIncluded ? 'bg-ok-dim text-ok' : 'bg-card-hi text-muted'}">
          <Icon name={st.siteCaIncluded ? 'check' : 'globe'} size={16} />
        </span>
        <div class="min-w-0 flex-1">
          <h2 id="siteca-h" class="font-semibold">Your sites’ HTTPS</h2>
          <p class="text-sm text-muted">
            {st.siteCaIncluded
              ? 'PHP trusts Pilotlight’s local CA, so code calling https:// on your own sites works.'
              : 'Add Pilotlight’s local CA so PHP code (Guzzle, Http::get…) can call your sites over https:// without certificate errors.'}
          </p>
        </div>
        {#if !st.siteCaIncluded}
          <Button size="sm" variant="primary" disabled={busy !== null} onclick={addSiteCa}>{busy === 'site-ca' ? 'Adding...' : 'Add local CA'}</Button>
        {/if}
      </section>
    {/if}

    <section aria-labelledby="custom-h">
      <div class="mb-2 flex flex-wrap items-center justify-between gap-2">
        <h2 id="custom-h" class="text-lg">Your certificates</h2>
        <div class="flex gap-2">
          <Button size="sm" variant="ghost" onclick={() => (pasting = !pasting)} aria-expanded={pasting}>Paste PEM</Button>
          <Button size="sm" icon="plus" disabled={busy !== null} onclick={addFile}>{busy === 'file' ? 'Adding...' : 'Add from file...'}</Button>
        </div>
      </div>
      <p class="mb-3 text-sm text-muted">
        A company proxy’s root, an internal CA, a self-signed API: certificates added here stay in the bundle through every update. They are kept in
        <span class="mono select-text">{st.customDir}</span>.
      </p>

      {#if pasting}
        <form
          class="mb-3 flex flex-col gap-2 rounded-panel border border-line bg-card p-4"
          onsubmit={(e) => {
            e.preventDefault();
            void addPasted();
          }}
        >
          <label class="text-sm text-muted" for="pem-input">One or more certificates, each from -----BEGIN CERTIFICATE----- to -----END CERTIFICATE-----</label>
          <textarea
            id="pem-input"
            class="mono h-40 rounded-ctl border border-line bg-surface p-2 text-xs text-fg"
            spellcheck="false"
            bind:value={pem}
            placeholder="-----BEGIN CERTIFICATE-----"
          ></textarea>
          <div class="flex gap-2">
            <Button type="submit" size="sm" variant="primary" disabled={busy !== null || !pem.includes('BEGIN')}>{busy === 'paste' ? 'Adding...' : 'Add'}</Button>
            <Button size="sm" variant="ghost" onclick={() => (pasting = false)}>Cancel</Button>
          </div>
        </form>
      {/if}

      {#if st.custom.length === 0}
        <p class="rounded-panel border border-dashed border-line px-4 py-6 text-center text-sm text-muted">None yet. PHP trusts curl.se’s list of public CAs.</p>
      {:else}
        <ul class="divide-y divide-line rounded-panel border border-line bg-card">
          {#each st.custom as c (c.file)}
            <li class="flex items-start gap-4 px-4 py-3">
              <div class="min-w-0 flex-1">
                <p class="truncate font-medium" title={c.subject}>{c.subject}</p>
                {#if c.issuer && c.issuer !== c.subject}<p class="truncate text-sm text-muted" title={c.issuer}>Issued by {c.issuer}</p>{/if}
                <p class="mt-0.5 flex flex-wrap items-center gap-x-3 text-xs text-faint">
                  {#if c.notAfter !== null}
                    <span class={c.expired ? 'text-danger' : ''}>{c.expired ? 'Expired' : 'Expires'} {date(c.notAfter)}</span>
                  {/if}
                  <span class="mono" title="SHA-256 {c.sha256}">{shortFp(c.sha256)}…</span>
                  <span class="mono">{c.file}</span>
                </p>
              </div>
              <Button size="sm" variant="ghost" icon="trash" disabled={busy !== null} aria-label="Remove {c.subject}" onclick={() => (removing = c)}>Remove</Button>
            </li>
          {/each}
        </ul>
      {/if}
    </section>
  </div>
{/if}

<Dialog open={removing !== null} title="Remove this certificate?" onclose={() => busy === null && (removing = null)} dismissable={busy === null}>
  {#if removing}
    <p class="text-sm text-muted">
      PHP stops trusting <span class="text-fg">{removing.subject}</span> on its next request. Its file, <span class="mono">{removing.file}</span>, is deleted.
    </p>
  {/if}
  {#snippet footer()}
    <Button variant="ghost" disabled={busy !== null} onclick={() => (removing = null)}>Cancel</Button>
    <Button variant="danger" disabled={busy !== null} onclick={confirmRemove}>{busy === 'remove' ? 'Removing...' : 'Remove'}</Button>
  {/snippet}
</Dialog>
