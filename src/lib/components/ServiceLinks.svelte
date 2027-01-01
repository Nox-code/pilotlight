<script lang="ts">
  import { api, errorMessage } from '../api';
  import { nav } from '../stores/nav.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { ServiceInfo } from '../types';
  import ActionButtons from './ActionButtons.svelte';
  import Icon from './Icon.svelte';

  interface Props {
    info: ServiceInfo;
    /** Show the open-in-browser link (only useful while the service is up). */
    showOpen?: boolean;
  }
  let { info, showOpen = true }: Props = $props();

  async function open(url: string) {
    try {
      await api.openPath(url);
    } catch (e) {
      toasts.push('error', errorMessage(e));
    }
  }
</script>

<div class="flex flex-wrap items-center gap-3 text-sm">
  <ActionButtons target={{ service: info.name }} where={info.label} inline />
  {#if info.logs.length > 0}
    <button type="button" class="inline-flex items-center gap-1 text-muted hover:text-fg" onclick={() => nav.showLogs(info.name)}>
      <Icon name="logs" size={14} /> Logs
    </button>
  {/if}
  {#if showOpen && info.openUrl}
    {const url = $derived(info.openUrl)}
    <button type="button" class="inline-flex items-center gap-1 text-muted hover:text-fg" title={url} onclick={() => open(url)}>
      <Icon name="external" size={14} />
      {info.openLabel ?? 'Open'}
    </button>
  {/if}
</div>
