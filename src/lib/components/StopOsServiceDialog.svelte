<script lang="ts">
  import { api, errorMessage, isCmdError } from '../api';
  import { toasts } from '../stores/toasts.svelte';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';

  interface Props {
    /** Windows service to stop; the dialog is open while this is set. */
    target: string | null;
    /** Who needs the port, for the explanation ("Apache"). */
    label: string;
    onclose: () => void;
    stopping?: boolean;
  }
  let { target, label, onclose, stopping = $bindable(false) }: Props = $props();

  async function confirm() {
    const name = target;
    if (!name) return;
    stopping = true;
    try {
      await api.stopOsService(name);
      toasts.push('success', `Stopped Windows service ${name}`);
    } catch (e) {
      if (isCmdError(e) && e.kind === 'cancelled') toasts.push('info', 'Elevation was cancelled, nothing changed');
      else toasts.push('error', errorMessage(e));
    } finally {
      stopping = false;
      onclose();
    }
  }
</script>

<Dialog open={target !== null} title="Stop Windows service" {onclose}>
  <p>
    This stops the Windows service <span class="mono">{target}</span> so {label} can use its port. A Windows permission
    (UAC) prompt will follow; Pilotlight only continues if you approve it.
  </p>
  {#snippet footer()}
    <Button variant="ghost" onclick={onclose}>Cancel</Button>
    <Button variant="danger" disabled={stopping} onclick={confirm}>Stop service {target}</Button>
  {/snippet}
</Dialog>
