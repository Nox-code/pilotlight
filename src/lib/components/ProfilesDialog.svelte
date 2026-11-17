<script lang="ts">
  import { api, errorMessage } from '../api';
  import { profiles, shortVersion } from '../stores/profiles.svelte';
  import { stack } from '../stores/stack.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { Profile, ProfileInfo } from '../types';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';
  import MoreMenu from './MoreMenu.svelte';

  const st = $derived(profiles.state);
  const busy = $derived(stack.busy);

  /** "Apache 2.4.71", "PHP 8.4.27", "MariaDB 12.3.3"...: the web server first, then switch order. */
  function summary(p: Profile): { text: string; title: string }[] {
    const labels = st?.labels ?? {};
    const web = p.webServer === 'nginx' ? 'nginx' : 'apache';
    const other = web === 'nginx' ? 'apache' : 'nginx';
    const rank = (k: string) => (k === web ? 0 : k === 'php' ? 1 : k === 'node' ? 3 : 2);
    // the web server not in use is saved too, but says nothing about the profile
    const entries = Object.entries(p.versions)
      .filter(([k]) => k !== other)
      .sort(([a], [b]) => rank(a) - rank(b) || a.localeCompare(b));
    const out = entries.map(([k, v]) => ({ text: `${/^mariadb/i.test(v) ? 'MariaDB' : (labels[k] ?? k)} ${shortVersion(v)}`, title: v }));
    if (!p.versions[web]) out.unshift({ text: web === 'nginx' ? 'Nginx' : 'Apache', title: 'web server' });
    return out;
  }
  const startLabels = (p: Profile) => p.start.map((k) => profiles.label(k));
  const change = (c: { key: string; from: string | null; to: string; label: string }) =>
    c.key === 'webServer'
      ? `Web server ${c.from === 'nginx' ? 'Nginx' : 'Apache'} → ${c.to === 'nginx' ? 'Nginx' : 'Apache'}`
      : `${c.label} ${c.from ? shortVersion(c.from) : 'none'} → ${shortVersion(c.to)}`;

  // ---- the save form: a new profile, or the current stack over an existing one ----
  let target = $state<string | null>(null);
  let name = $state('');
  let start = $state<string[]>([]);
  let saving = $state(false);
  let formError = $state<string | null>(null);
  let seededFor = -1;

  function resetForm() {
    target = null;
    name = '';
    start = (st?.startable ?? []).filter((s) => s.running).map((s) => s.key);
    formError = null;
  }
  // seed the form once per opening, from the list read on open (what runs now)
  $effect(() => {
    if (profiles.dialogOpen && st && profiles.opened > 0 && profiles.opened !== seededFor) {
      seededFor = profiles.opened;
      resetForm();
    }
  });

  function replaceWith(p: ProfileInfo) {
    target = p.profile.id;
    name = p.profile.name;
    // it captures the stack as it is now, so what runs now is ticked (the list can be changed)
    start = (st?.startable ?? []).filter((s) => s.running).map((s) => s.key);
    formError = null;
  }
  function toggle(key: string, on: boolean) {
    start = on ? [...start, key] : start.filter((k) => k !== key);
  }
  async function save() {
    saving = true;
    formError = null;
    try {
      const was = target;
      profiles.state = await api.saveProfile(target, name, start);
      toasts.push('success', was ? `Profile ${name.trim()} now has the stack as it is` : `Saved profile ${name.trim()}`);
      resetForm();
    } catch (e) {
      formError = errorMessage(e);
    } finally {
      saving = false;
    }
  }

  // ---- rename / delete in a row ----
  let renaming = $state<string | null>(null);
  let newName = $state('');
  let deleting = $state<string | null>(null);
  let rowError = $state<{ id: string; msg: string } | null>(null);

  async function rename(id: string) {
    try {
      profiles.state = await api.renameProfile(id, newName);
      renaming = null;
      rowError = null;
    } catch (e) {
      rowError = { id, msg: errorMessage(e) };
    }
  }
  async function remove(id: string) {
    try {
      profiles.state = await api.deleteProfile(id);
      deleting = null;
      if (target === id) resetForm();
    } catch (e) {
      rowError = { id, msg: errorMessage(e) };
    }
  }
</script>

<Dialog open={profiles.dialogOpen} title="Profiles" width="42rem" onclose={() => (profiles.dialogOpen = false)}>
  <div class="flex flex-col gap-4 text-sm">
    <p class="text-muted">
      A profile saves which PHP, web server, database and Node versions the stack uses, and what to start. Switching stops every service and site
      process, changes what differs (PHP's PATH and config hooks too, with backups), then starts what the profile lists.
    </p>
    {#if profiles.loadError}<p class="text-danger" role="alert">{profiles.loadError}</p>{/if}
    {#if profiles.switching}<p class="text-accent" role="status">Switching to {profiles.switching}...</p>{/if}

    {#if st && st.profiles.length}
      <ul class="divide-y divide-line rounded-panel border border-line bg-card" aria-label="Saved profiles">
        {#each st.profiles as p (p.profile.id)}
          {@const id = p.profile.id}
          <li class="flex flex-col gap-1.5 px-4 py-3">
            <div class="flex items-center gap-2">
              {#if renaming === id}
                <form
                  class="flex flex-1 items-center gap-2"
                  onsubmit={(e) => {
                    e.preventDefault();
                    void rename(id);
                  }}
                >
                  <label class="sr-only" for="rename-{id}">New name</label>
                  <!-- svelte-ignore a11y_autofocus -->
                  <input id="rename-{id}" class="h-7 min-w-0 flex-1 rounded-ctl border border-line bg-surface px-2 text-fg" maxlength="60" bind:value={newName} autofocus />
                  <Button size="sm" variant="primary" type="submit">Rename</Button>
                  <Button size="sm" variant="ghost" onclick={() => (renaming = null)}>Cancel</Button>
                </form>
              {:else}
                <span class="font-semibold text-fg">{p.profile.name}</span>
                {#if p.active}<span class="rounded-full bg-ok/15 px-2 py-0.5 text-xs text-ok">active</span>{/if}
                <span class="flex-1"></span>
                {#if deleting === id}
                  <span class="text-muted">Delete it?</span>
                  <Button size="sm" variant="danger" onclick={() => remove(id)}>Delete</Button>
                  <Button size="sm" variant="ghost" onclick={() => (deleting = null)}>Cancel</Button>
                {:else}
                  {#if !p.active}
                    <Button
                      size="sm"
                      variant="primary"
                      disabled={busy || p.problems.length > 0}
                      title={p.problems.join('; ')}
                      onclick={() => profiles.apply(id)}
                    >
                      {profiles.switching === p.profile.name ? 'Switching...' : 'Switch'}
                    </Button>
                  {/if}
                  <MoreMenu
                    label="More for {p.profile.name}"
                    items={[
                      { label: 'Rename', icon: 'pencil', onclick: () => ((renaming = id), (newName = p.profile.name), (rowError = null)) },
                      { label: 'Replace with the current stack', icon: 'download', onclick: () => replaceWith(p) },
                      { label: 'Delete', icon: 'trash', danger: true, onclick: () => (deleting = id) },
                    ]}
                  />
                {/if}
              {/if}
            </div>
            <p class="flex flex-wrap gap-1.5">
              {#each summary(p.profile) as s (s.text)}
                <span class="mono rounded-full bg-card-hi px-2 py-0.5 text-xs text-muted" title={s.title}>{s.text}</span>
              {/each}
            </p>
            <p class="text-xs text-faint">Starts: {startLabels(p.profile).join(', ') || 'nothing'}</p>
            {#if !p.active && p.changes.length}
              <p class="text-xs text-muted">Switching changes {p.changes.map(change).join(', ')}.</p>
            {/if}
            {#each p.problems as m (m)}
              <p class="flex items-start gap-1.5 text-xs text-danger"><Icon name="x" size={12} class="mt-0.5 shrink-0" />{m}</p>
            {/each}
            {#each p.notes as m (m)}
              <p class="flex items-start gap-1.5 text-xs text-faint"><Icon name="alert" size={12} class="mt-0.5 shrink-0" />{m}</p>
            {/each}
            {#if rowError?.id === id}<p class="text-xs text-danger" role="alert">{rowError.msg}</p>{/if}
          </li>
        {/each}
      </ul>
    {:else if st}
      <p class="text-muted">No profiles yet. Save the stack as it is now below, change versions, and save another.</p>
    {/if}

    {#if st}
      <form
        class="flex flex-col gap-3 rounded-panel border border-line px-4 py-3"
        aria-label="Save the current stack"
        onsubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <h3 class="text-xs font-semibold tracking-wide text-muted uppercase">
          {target ? `Replace ${st.profiles.find((p) => p.profile.id === target)?.profile.name ?? ''} with the stack as it is now` : 'Save the stack as it is now'}
        </h3>
        <p class="flex flex-wrap gap-1.5">
          {#each summary(st.current) as s (s.text)}
            <span class="mono rounded-full bg-card-hi px-2 py-0.5 text-xs text-muted" title={s.title}>{s.text}</span>
          {/each}
        </p>
        <div class="flex items-center gap-2">
          <label for="profile-name" class="text-muted">Name</label>
          <input id="profile-name" class="h-8 min-w-0 flex-1 rounded-ctl border border-line bg-surface px-2 text-fg" maxlength="60" placeholder="Laravel 11 on PHP 8.3" bind:value={name} />
        </div>
        {#if st.startable.length}
          <fieldset class="flex flex-col gap-1">
            <legend class="mb-1 text-muted">After switching to it, start</legend>
            <div class="grid grid-cols-2 gap-x-4 gap-y-1">
              {#each st.startable as s (s.key)}
                <label class="flex min-w-0 items-center gap-2">
                  <input type="checkbox" class="size-4 accent-accent" checked={start.includes(s.key)} onchange={(e) => toggle(s.key, e.currentTarget.checked)} />
                  <span class="truncate">{s.label}</span>
                  {#if s.running}<span class="text-xs text-faint">running</span>{/if}
                </label>
              {/each}
            </div>
          </fieldset>
        {/if}
        {#if formError}<p class="text-danger" role="alert">{formError}</p>{/if}
        <div class="flex justify-end gap-2">
          {#if target}<Button variant="ghost" onclick={resetForm}>Cancel</Button>{/if}
          <Button variant="primary" type="submit" icon="plus" disabled={saving || !name.trim()}>{saving ? 'Saving...' : target ? 'Replace' : 'Save profile'}</Button>
        </div>
      </form>
    {/if}
  </div>
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (profiles.dialogOpen = false)}>Close</Button>
  {/snippet}
</Dialog>
