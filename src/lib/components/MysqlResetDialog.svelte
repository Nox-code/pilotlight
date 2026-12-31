<script lang="ts">
  import { api, errorMessage } from '../api';
  import { toasts } from '../stores/toasts.svelte';
  import type { AppConfig } from '../types';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';

  interface Props {
    open: boolean;
    onclose: () => void;
    /** After a successful reset, with the saved config. */
    ondone?: (config: AppConfig) => void;
  }
  let { open, onclose, ondone }: Props = $props();

  let password = $state('');
  let confirm = $state('');
  let resetting = $state(false);
  let error = $state<string | null>(null);

  $effect(() => {
    if (open) {
      password = '';
      confirm = '';
      error = null;
    }
  });

  const mismatch = $derived(confirm !== '' && password !== confirm);
  const canReset = $derived(!resetting && password === confirm);

  async function reset() {
    resetting = true;
    error = null;
    try {
      const cfg = await api.resetMysqlRootPassword(password);
      toasts.push('success', password ? 'MySQL root password changed' : 'MySQL root now has no password');
      ondone?.(cfg);
      onclose();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      resetting = false;
    }
  }

  function close() {
    if (!resetting) onclose();
  }
</script>

<Dialog {open} title="Reset MySQL root password" onclose={close} dismissable={!resetting}>
  <form
    id="mysql-reset"
    class="flex flex-col gap-3"
    onsubmit={(e) => {
      e.preventDefault();
      if (canReset) void reset();
    }}
  >
    <p class="text-sm text-muted">
      Sets a new password for MySQL's root user. You don't need the old one. MySQL restarts (it's left stopped if it isn't
      running now), so anything connected to it loses its connection for a few seconds.
    </p>
    <label class="flex flex-col gap-1 text-sm">
      <span class="text-muted">New password</span>
      <input
        type="password"
        class="mono h-control-md rounded-ctl border border-line bg-surface px-3 text-fg placeholder:text-faint"
        bind:value={password}
        placeholder="leave empty for no password"
        autocomplete="new-password"
        disabled={resetting}
      />
    </label>
    <label class="flex flex-col gap-1 text-sm">
      <span class="text-muted">Type it again</span>
      <input
        type="password"
        class="mono h-control-md rounded-ctl border border-line bg-surface px-3 text-fg"
        bind:value={confirm}
        autocomplete="new-password"
        aria-invalid={mismatch}
        disabled={resetting}
      />
    </label>
    {#if mismatch}<p class="text-sm text-danger">The passwords don't match.</p>{/if}
    <p class="text-xs text-faint">
      Pilotlight saves root and this password as its MySQL login. Sites you already made keep their old DB_PASSWORD in .env.
    </p>
    {#if resetting}
      <p class="flex items-center gap-2 text-sm" role="status"><span class="size-2 animate-pulse rounded-full bg-accent"></span> Restarting MySQL...</p>
    {/if}
    {#if error}<p class="text-sm text-danger" role="alert">{error}</p>{/if}
  </form>
  {#snippet footer()}
    <Button variant="ghost" disabled={resetting} onclick={close}>Cancel</Button>
    <Button variant="danger" type="submit" form="mysql-reset" disabled={!canReset}>{resetting ? 'Resetting...' : 'Reset password'}</Button>
  {/snippet}
</Dialog>
