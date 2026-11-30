<script lang="ts">
  /** Offers the newer Pilotlight a check found (see stores/updates). Shown above every page. */
  import { api, errorMessage } from '../api';
  import { updates } from '../stores/updates.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import Banner from './Banner.svelte';
  import Button from './Button.svelte';

  const update = $derived(updates.available!);

  function whatsNew() {
    api.openProjectPage('releases').catch((err) => toasts.push('error', `Open GitHub: ${errorMessage(err)}`));
  }
</script>

<div data-update-banner>
  <Banner tone="info" icon="download" title="Pilotlight {update.version} is available">
    {#if updates.installing}
      <span aria-live="polite">{updates.status}</span>
    {:else if updates.error}
      <span class="text-danger">The update didn't install: {updates.error}</span>
    {:else}
      You have {update.current}. Installing closes Pilotlight for a few seconds and reopens it.
      {updates.keepServices
        ? 'Running services keep running.'
        : 'Running services are stopped first, the way quitting stops them.'}
    {/if}
    {#snippet actions()}
      {#if !updates.installing}
        <Button size="sm" variant="ghost" onclick={() => updates.dismiss()}>Not now</Button>
        <Button size="sm" icon="external" onclick={whatsNew}>What's new</Button>
      {/if}
      <Button size="sm" variant="primary" icon="download" disabled={updates.installing} onclick={() => updates.install()}>
        {updates.error ? 'Try again' : 'Install and restart'}
      </Button>
    {/snippet}
  </Banner>
</div>
