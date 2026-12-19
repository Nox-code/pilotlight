<script lang="ts">
  import { php } from '../stores/php.svelte';
  import { services } from '../stores/services.svelte';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';

  const target = $derived(php.state?.versions.find((v) => v.folder === php.pendingSwitch) ?? null);
  const running = $derived(
    services.statuses
      .filter((s) => s.state === 'running' || s.state === 'starting')
      .map((s) => services.list.find((i) => i.name === s.name)?.label ?? s.name),
  );

  function cancel() {
    php.pendingSwitch = null;
  }

  function confirm() {
    const folder = php.pendingSwitch;
    php.pendingSwitch = null;
    if (folder) void php.switchTo(folder);
  }
</script>

<Dialog open={php.pendingSwitch !== null} title="Switch PHP version" onclose={cancel} width="36rem">
  <p>
    Switch to <span class="font-semibold">PHP {target?.version ?? php.pendingSwitch}</span>? This changes your
    machine setup, not just Pilotlight:
  </p>
  <ul class="mt-3 list-disc space-y-1.5 pl-6 text-fg">
    <li>
      {#if running.length}
        These services will be stopped and restarted: <span class="font-semibold">{running.join(', ')}</span>.
      {:else}
        No services are running, so none will be restarted.
      {/if}
    </li>
    <li>Any php, apache and mysql processes under the stack root will be killed, even ones Pilotlight did not start.</li>
    <li>The <span class="mono">bin\php</span> entry in your user PATH will be replaced.</li>
    <li>Apache PHP config files will be rewritten (backups are kept).</li>
  </ul>
  {#if php.state?.apacheModPhp}
    <p class="mt-3 flex items-start gap-2 text-accent" role="alert">
      <span class="mt-0.5 shrink-0"><Icon name="alert" size={15} /></span>
      <span>
        Apache loads PHP through <span class="mono">mod_php.conf</span>, which this switch doesn't change: it will keep
        serving <span class="mono">{php.state.apacheModPhp.folder ?? 'the PHP that file names'}</span>. Use mod_fcgid
        on the PHP page to have Apache follow the switch.
      </span>
    </p>
  {/if}
  <p class="mt-3 text-muted">Open a new terminal afterwards: terminals that are already open keep the old PATH.</p>
  {#snippet footer()}
    <Button variant="ghost" onclick={cancel}>Cancel</Button>
    <Button variant="primary" onclick={confirm}>Switch PHP</Button>
  {/snippet}
</Dialog>
