<script lang="ts">
  import { onMount } from 'svelte';
  import { api, errorMessage } from '../lib/api';
  import Button from '../lib/components/Button.svelte';
  import Icon from '../lib/components/Icon.svelte';
  import MysqlResetDialog from '../lib/components/MysqlResetDialog.svelte';
  import { copyText } from '../lib/clipboard';
  import { php } from '../lib/stores/php.svelte';
  import { services } from '../lib/stores/services.svelte';
  import { sites } from '../lib/stores/sites.svelte';
  import { toasts } from '../lib/stores/toasts.svelte';
  import { updates } from '../lib/stores/updates.svelte';
  import { applyTheme, themes, themeStyle } from '../lib/themes.svelte';
  import { contrastIssues, MIN_TEXT_RATIO } from '../lib/contrast';
  import { applyDensity, readDensity, type Density } from '../lib/density';

  let density = $state<Density>(readDensity());
  function setDensity(d: Density) {
    density = d;
    applyDensity(d);
  }
  const DENSITIES: { value: Density; label: string }[] = [
    { value: 'comfortable', label: 'Comfortable' },
    { value: 'compact', label: 'Compact' },
  ];
  import type { AppConfig, Prefs } from '../lib/types';

  let config = $state<AppConfig | null>(null);
  let resetOpen = $state(false);
  let loadError = $state<string | null>(null);
  let rootInput = $state('');
  let saving = $state(false);
  let rootError = $state<string | null>(null);
  let reloading = $state(false);

  const folders = $derived(
    config
      ? [
          { label: 'Stack root', path: config.root },
          { label: 'Pilotlight home', path: config.home },
          { label: 'Services', path: config.servicesDir },
          { label: 'Scripts', path: config.scriptsDir },
          { label: 'Logs', path: config.logsDir },
          { label: 'Backups', path: config.backupsDir },
        ].filter((f) => f.path !== '')
      : [],
  );

  onMount(async () => {
    void themes.refresh().catch(() => {});
    try {
      config = await api.getConfig();
      rootInput = config.root;
    } catch (e) {
      loadError = errorMessage(e);
    }
  });

  async function saveRoot(ev: SubmitEvent) {
    ev.preventDefault();
    const value = rootInput.trim();
    if (value === '') {
      rootError = 'Enter the folder that contains your bin folder, for example C:\\pilotlight or C:\\laragon.';
      return;
    }
    saving = true;
    rootError = null;
    try {
      config = await api.setRoot(value);
      rootInput = config.root;
      if (config.rootValid) {
        toasts.push('success', `Stack root set to ${config.root}`);
        await services.refresh();
        void php.refresh();
      } else {
        rootError = `No bin folder with services was found in ${config.root}. Check the path and try again.`;
      }
    } catch (e) {
      rootError = errorMessage(e);
    } finally {
      saving = false;
    }
  }

  let savingPrefs = $state(false);

  /** Saves one changed preference; on failure the UI snaps back to what pilotlight.json holds. */
  const agentCommand = $derived(config ? `claude mcp add --scope user pilotlight -- "${config.exe}" mcp` : '');

  async function copyAgentCommand() {
    if (await copyText(agentCommand)) toasts.push('success', 'Command copied');
    else toasts.push('error', 'Could not copy to the clipboard');
  }

  async function savePrefs(patch: Partial<Prefs>) {
    if (!config) return;
    const before = config.prefs;
    const next = { ...before, ...patch };
    config.prefs = next;
    if (patch.theme) applyTheme(themes.find(patch.theme));
    savingPrefs = true;
    try {
      config = await api.setPrefs(patch);
      updates.applyPrefs(config.prefs);
    } catch (e) {
      if (config) config.prefs = before;
      applyTheme(themes.find(before.theme));
      toasts.push('error', `Save settings: ${errorMessage(e)}`);
    } finally {
      savingPrefs = false;
    }
  }

  async function checkNow() {
    const found = await updates.check();
    if (found) updates.dismissed = null; // asked for it: show the banner again
  }

  const updateLine = $derived.by(() => {
    if (updates.checking) return '';
    if (updates.error) return `Couldn't check: ${updates.error}`;
    if (updates.available) return `Pilotlight ${updates.available.version} is available. Install it from the banner at the top.`;
    if (updates.lastChecked) return `You have the latest version. Checked at ${updates.lastChecked.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}.`;
    return '';
  });

  const current = $derived(config ? themes.find(config.prefs.theme) : null);

  async function reloadThemes() {
    try {
      await themes.apply(config?.prefs.theme);
      const n = themes.state?.errors.length ?? 0;
      toasts.push(n ? 'error' : 'success', n ? `${n} theme file${n === 1 ? '' : 's'} could not be read (see Settings)` : 'Themes reloaded');
    } catch (e) {
      toasts.push('error', `Themes: ${errorMessage(e)}`);
    }
  }
  async function openThemesFolder() {
    if (themes.state) await open(themes.state.dir);
  }
  async function importTheme() {
    try {
      const id = await api.importTheme();
      if (!id) return;
      await themes.refresh();
      toasts.push('success', `Imported ${themes.find(id)?.name ?? id}. Pick it below.`);
    } catch (e) {
      toasts.push('error', `Import theme: ${errorMessage(e)}`);
    }
  }
  async function copyTheme(id: string) {
    try {
      const path = await api.copyTheme(id);
      await themes.refresh();
      toasts.push('success', `Copied to ${path}. Edit it, then press Reload.`);
      await api.openPath(path);
    } catch (e) {
      toasts.push('error', `Copy theme: ${errorMessage(e)}`);
    }
  }

  async function open(path: string) {
    try {
      await api.openPath(path);
    } catch (e) {
      toasts.push('error', `Open folder: ${errorMessage(e)}`);
    }
  }

  async function reload() {
    reloading = true;
    const ok = await services.refresh();
    reloading = false;
    if (!ok) return; // refresh already toasted the error
    const broken = services.list.filter((s) => s.error);
    if (broken.length) toasts.push('error', `${broken.length} manifest(s) have errors: ${broken.map((s) => s.name).join(', ')}`);
    else toasts.push('success', `Reloaded ${services.list.length} service manifest${services.list.length === 1 ? '' : 's'}`);
  }
</script>

{#if loadError}
  <p class="text-danger" role="alert">Could not read settings: {loadError}</p>
{:else if config === null}
  <p class="text-muted" role="status">Loading settings...</p>
{:else}
  <div class="mx-auto flex max-w-3xl flex-col gap-6">
    {#if !config.rootValid}
      <section class="rounded-panel border border-accent/50 bg-accent-dim p-5" aria-labelledby="onboard">
        <h2 id="onboard" class="text-xl">Choose your root folder</h2>
        <p class="mt-1.5 max-w-prose text-fg">
          Pilotlight looks for <span class="mono">bin\&lt;service&gt;\&lt;version&gt;</span> inside one root folder, such as
          <span class="mono">C:\pilotlight</span> or an existing <span class="mono">C:\laragon</span>. Pilotlight never downloads
          binaries: put Apache, MySQL, PHP and the rest there first, then enter the folder below.
        </p>
      </section>
    {/if}

    {#if config.homeFallback}
      <div class="flex items-start gap-3 rounded-panel border border-warn/40 bg-warn-dim px-4 py-3" role="alert">
        <span class="mt-0.5 text-warn"><Icon name="alert" size={16} /></span>
        <p class="text-fg">
          Pilotlight cannot write next to its own exe, so it keeps its data in
          <span class="mono break-all select-text">{config.home}</span> instead.
        </p>
      </div>
    {/if}

    <section aria-labelledby="root-h">
      <div class="mb-2 flex items-center gap-3">
        <h2 id="root-h" class="text-lg">Stack root</h2>
        <span
          class="rounded-full px-2.5 py-0.5 text-xs {config.mode === 'laragon'
            ? 'bg-ok-dim text-ok'
            : 'bg-card-hi text-info'}"
        >
          {config.mode === 'laragon' ? 'Laragon-compatible' : 'Standalone'}
        </span>
      </div>
      <form class="flex flex-col gap-2" onsubmit={saveRoot}>
        <div class="flex gap-2">
          <input
            type="text"
            class="mono h-control-md min-w-0 flex-1 rounded-ctl border bg-surface px-3 text-fg placeholder:text-faint {rootError
              ? 'border-danger'
              : 'border-line'}"
            placeholder="C:\pilotlight"
            aria-label="Stack root folder"
            aria-invalid={rootError ? 'true' : undefined}
            aria-describedby="root-msg"
            autocomplete="off"
            spellcheck="false"
            bind:value={rootInput}
          />
          <Button type="submit" variant="primary" disabled={saving}>{saving ? 'Checking...' : 'Save root'}</Button>
        </div>
        <p id="root-msg" class="min-h-5 text-sm {rootError ? 'text-danger' : config.rootValid ? 'text-ok' : 'text-muted'}">
          {#if rootError}
            {rootError}
          {:else if config.rootValid}
            Root is valid. {config.mode === 'laragon' ? 'laragon.ini found, so Pilotlight keeps it in step.' : 'No laragon.ini here, so Pilotlight manages everything itself.'}
          {:else}
            Enter a folder to get started.
          {/if}
        </p>
      </form>
    </section>

    <section aria-labelledby="sites-h">
      <h2 id="sites-h" class="mb-2 text-lg">Sites and terminal</h2>
      <fieldset class="grid grid-cols-[10rem_1fr] items-center gap-x-4 gap-y-3 rounded-panel border border-line bg-card p-4" disabled={savingPrefs}>
        <legend class="sr-only">Sites and terminal</legend>
        <label for="tld" class="text-muted">Domain ending</label>
        <div class="flex items-center gap-2">
          <span class="mono text-faint">site.</span>
          <input
            id="tld"
            class="mono h-control-md w-40 rounded-ctl border border-line bg-surface px-3 text-fg"
            value={config.prefs.sitesTld}
            spellcheck="false"
            aria-describedby="tld-hint"
            onchange={(e) => savePrefs({ sitesTld: e.currentTarget.value }).then(() => sites.refresh())}
          />
          <span id="tld-hint" class="text-xs text-faint">.test is the safe default. .dev, .app and .local are refused.</span>
        </div>
        <label for="sites-dir" class="text-muted">Sites folder</label>
        <input
          id="sites-dir"
          class="mono h-control-md rounded-ctl border border-line bg-surface px-3 text-fg placeholder:text-faint"
          value={config.prefs.sitesDir}
          placeholder="{config.root || 'root'}\www (default)"
          spellcheck="false"
          onchange={(e) => savePrefs({ sitesDir: e.currentTarget.value }).then(() => sites.refresh())}
        />
        <label for="terminal" class="text-muted">Terminal</label>
        <select
          id="terminal"
          class="h-control-md w-60 rounded-ctl border border-line bg-surface px-2.5 text-fg"
          value={config.prefs.terminal}
          onchange={(e) => savePrefs({ terminal: e.currentTarget.value as Prefs['terminal'] })}
        >
          <option value="powershell">Windows PowerShell</option>
          <option value="pwsh">PowerShell 7 (pwsh)</option>
          <option value="cmd">Command Prompt</option>
        </select>
        <label for="mysql-user" class="text-muted">MySQL login</label>
        <div class="flex flex-wrap items-center gap-2">
          <input
            id="mysql-user"
            class="mono h-control-md w-40 rounded-ctl border border-line bg-surface px-3 text-fg"
            value={config.prefs.mysqlUser}
            spellcheck="false"
            autocomplete="off"
            aria-label="MySQL user"
            onchange={(e) => savePrefs({ mysqlUser: e.currentTarget.value })}
          />
          <input
            type="password"
            class="mono h-control-md w-48 rounded-ctl border border-line bg-surface px-3 text-fg placeholder:text-faint"
            value={config.prefs.mysqlPassword}
            placeholder="no password"
            autocomplete="off"
            aria-label="MySQL password"
            aria-describedby="mysql-hint"
            onchange={(e) => savePrefs({ mysqlPassword: e.currentTarget.value })}
          />
          <Button size="sm" variant="ghost" icon="restart" onclick={() => (resetOpen = true)}>Reset root password...</Button>
          <span id="mysql-hint" class="w-full text-xs text-faint">Used by New site and actions; kept in pilotlight.json as plain text.</span>
        </div>
        <label for="ngrok-token" class="text-muted">ngrok authtoken</label>
        <div class="flex flex-wrap items-center gap-2">
          <input
            id="ngrok-token"
            type="password"
            class="mono h-control-md w-80 rounded-ctl border border-line bg-surface px-3 text-fg placeholder:text-faint"
            value={config.prefs.ngrokAuthtoken}
            placeholder="from ngrok's own config"
            autocomplete="off"
            spellcheck="false"
            aria-describedby="ngrok-hint"
            onchange={(e) => savePrefs({ ngrokAuthtoken: e.currentTarget.value.trim() })}
          />
          <span id="ngrok-hint" class="w-full text-xs text-faint">
            Only for sharing a site through ngrok (the Cloudflare tunnel needs no account). From dashboard.ngrok.com; kept in pilotlight.json as
            plain text and handed to ngrok in its environment.
          </span>
        </div>
      </fieldset>
      <p class="mt-2 text-xs text-faint">
        Changing the domain ending takes effect on the Sites page after Apply (Apache vhosts and the hosts file).
      </p>
    </section>

    <section aria-labelledby="startup-h">
      <h2 id="startup-h" class="mb-2 text-lg">Startup and alerts</h2>
      <fieldset class="flex flex-col gap-1 rounded-panel border border-line bg-card p-4" disabled={savingPrefs}>
        <legend class="sr-only">Startup and alerts</legend>
        <label class="flex items-start gap-2.5 py-1">
          <input
            type="checkbox"
            class="mt-1 size-4 accent-accent"
            checked={config.prefs.launchAtLogin}
            onchange={(e) => savePrefs({ launchAtLogin: e.currentTarget.checked })}
          />
          <span>
            Start Pilotlight when I sign in to Windows
            <span class="block text-xs text-faint">Pilotlight opens hidden in the tray. Stored in your user's Run key (HKCU).</span>
          </span>
        </label>
        <label class="flex items-start gap-2.5 py-1">
          <input
            type="checkbox"
            class="mt-1 size-4 accent-accent"
            checked={config.prefs.startOnLaunch}
            onchange={(e) => savePrefs({ startOnLaunch: e.currentTarget.checked })}
          />
          <span>
            Start all services when Pilotlight opens
            <span class="block text-xs text-faint">Same as Start all. Skipped while Laragon is running.</span>
          </span>
        </label>
        <label class="flex items-start gap-2.5 py-1">
          <input
            type="checkbox"
            class="mt-1 size-4 accent-accent"
            checked={config.prefs.notifyCrash}
            onchange={(e) => savePrefs({ notifyCrash: e.currentTarget.checked })}
          />
          <span>
            Notify me when a service crashes
            <span class="block text-xs text-faint">A Windows notification while Pilotlight is hidden; inside Pilotlight you always get a message.</span>
          </span>
        </label>
        <div class="my-1 border-t border-line"></div>
        <label class="flex flex-wrap items-center gap-2.5 py-1">
          <span>Keep the last</span>
          <input
            type="number"
            min="0"
            max="5000"
            step="10"
            class="mono h-8 w-24 rounded-ctl border border-line bg-surface px-2 text-fg"
            value={config.prefs.notifyHistory}
            onchange={(e) => {
              const n = Math.min(5000, Math.max(0, Math.floor(Number(e.currentTarget.value) || 0)));
              e.currentTarget.value = String(n);
              toasts.setLimit(n);
              void savePrefs({ notifyHistory: n });
            }}
          />
          <span>notifications</span>
          <Button size="sm" variant="ghost" icon="bell" onclick={() => toasts.open()}>Show them</Button>
          <span class="block w-full text-xs text-faint">
            Every message Pilotlight shows is kept for the bell in the top bar, so errors can be read and copied later. 0 keeps none.
          </span>
        </label>
      </fieldset>
    </section>

    <section aria-labelledby="updates-h">
      <h2 id="updates-h" class="mb-2 text-lg">Updates</h2>
      <div class="flex flex-col gap-2 rounded-panel border border-line bg-card p-4">
        <label class="flex items-start gap-2.5 py-1">
          <input
            type="checkbox"
            class="mt-1 size-4 accent-accent"
            disabled={savingPrefs}
            checked={config.prefs.checkForUpdates}
            onchange={(e) => savePrefs({ checkForUpdates: e.currentTarget.checked })}
          />
          <span>
            Check for updates automatically
            <span class="block text-xs text-faint">
              A few seconds after Pilotlight opens, then once a day. Pilotlight always asks before installing.
            </span>
          </span>
        </label>
        <div class="flex items-center gap-3">
          <Button size="sm" icon="download" disabled={updates.checking || updates.installing} onclick={checkNow}>
            {updates.checking ? 'Checking…' : 'Check for updates'}
          </Button>
          <span class="text-sm {updates.error ? 'text-danger' : 'text-muted'}" aria-live="polite">{updateLine}</span>
        </div>
      </div>
    </section>

    <section aria-labelledby="behaviour-h">
      <h2 id="behaviour-h" class="mb-2 text-lg">Closing Pilotlight</h2>
      <fieldset class="flex flex-col gap-1 rounded-panel border border-line bg-card p-4" disabled={savingPrefs}>
        <legend class="sr-only">When you close the window</legend>
        <p class="mb-1 text-muted">When you close the window:</p>
        <label class="flex items-start gap-2.5 py-1">
          <input
            type="radio"
            name="close"
            class="mt-1 size-4 accent-accent"
            checked={config.prefs.closeToTray}
            onchange={() => savePrefs({ closeToTray: true })}
          />
          <span>
            Keep running in the tray
            <span class="block text-xs text-faint">Services keep running. Quit from the tray icon menu.</span>
          </span>
        </label>
        <label class="flex items-start gap-2.5 py-1">
          <input
            type="radio"
            name="close"
            class="mt-1 size-4 accent-accent"
            checked={!config.prefs.closeToTray}
            onchange={() => savePrefs({ closeToTray: false })}
          />
          <span>
            Quit Pilotlight
            <span class="block text-xs text-faint">Same as Quit in the tray menu.</span>
          </span>
        </label>
        <div class="my-2 border-t border-line"></div>
        <p class="mb-1 text-muted">When Pilotlight quits (or crashes):</p>
        <label class="flex items-start gap-2.5 py-1">
          <input
            type="radio"
            name="exit"
            class="mt-1 size-4 accent-accent"
            checked={!config.prefs.keepServicesOnExit}
            onchange={() => savePrefs({ keepServicesOnExit: false })}
          />
          <span>
            Stop the services Pilotlight runs
            <span class="block text-xs text-faint">Gracefully on Quit. If Pilotlight crashes, Windows ends them at once.</span>
          </span>
        </label>
        <label class="flex items-start gap-2.5 py-1">
          <input
            type="radio"
            name="exit"
            class="mt-1 size-4 accent-accent"
            checked={config.prefs.keepServicesOnExit}
            onchange={() => savePrefs({ keepServicesOnExit: true })}
          />
          <span>
            Leave them running
            <span class="block text-xs text-faint">
              Your sites stay up without Pilotlight. The next time Pilotlight opens it takes them back over, so Stop works as usual.
            </span>
          </span>
        </label>
        <label class="flex items-start gap-2.5 py-1 pl-6 {config.prefs.keepServicesOnExit ? 'opacity-50' : ''}">
          <input
            type="checkbox"
            class="mt-1 size-4 accent-danger"
            checked={config.prefs.killStackOnQuit}
            disabled={config.prefs.keepServicesOnExit}
            onchange={(e) => savePrefs({ killStackOnQuit: e.currentTarget.checked })}
          />
          <span>
            Also kill stack processes Pilotlight did not start
            <span class="block text-xs text-faint">Like Nuke, but leaves your PATH alone.</span>
          </span>
        </label>
      </fieldset>
    </section>

    <section aria-labelledby="agent-h">
      <h2 id="agent-h" class="mb-2 text-lg">Agent access</h2>
      <div class="flex flex-col gap-2 rounded-panel border border-line bg-card p-4">
        <label class="flex items-start gap-2.5 py-1">
          <input
            type="checkbox"
            class="mt-1 size-4 accent-accent"
            disabled={savingPrefs}
            checked={config.prefs.agentAccess}
            onchange={(e) => savePrefs({ agentAccess: e.currentTarget.checked })}
          />
          <span>
            Let AI agents on this PC read this setup
            <span class="block text-xs text-faint">
              Services, sites, PHP, logs and Doctor's findings. Agents can't start, stop or change anything through it. What they read goes to
              whoever runs their AI model. Passwords and keys in logs are hidden where Pilotlight recognises them.
            </span>
          </span>
        </label>
        {#if config.prefs.agentAccess}
          <p class="text-sm text-muted">To add Pilotlight to Claude Code, run this in a terminal:</p>
          <div class="flex items-start gap-3">
            <code data-agent-command class="mono min-w-0 flex-1 rounded-ctl bg-surface px-3 py-2 text-xs break-all select-text">{agentCommand}</code>
            <Button size="sm" icon="copy" onclick={copyAgentCommand}>Copy</Button>
          </div>
        {/if}
      </div>
    </section>

    <section aria-labelledby="density-h">
      <h2 id="density-h" class="mb-2 text-lg">Density</h2>
      <p class="mb-3 text-sm text-muted">
        Compact tightens buttons, fields, the sidebar and lists. It is remembered on this PC, not in your Pilotlight settings file.
      </p>
      <div class="inline-flex gap-0.5 rounded-ctl border border-line bg-card p-0.5" role="radiogroup" aria-labelledby="density-h">
        {#each DENSITIES as d (d.value)}
          <button
            type="button"
            role="radio"
            aria-checked={density === d.value}
            class="h-control-md rounded-ctl px-3.5 text-sm transition-colors duration-150 {density === d.value
              ? 'bg-card-hi text-fg'
              : 'text-muted hover:text-fg'}"
            onclick={() => setDensity(d.value)}
          >
            {d.label}
          </button>
        {/each}
      </div>
    </section>

    <section aria-labelledby="theme-h">
      <div class="mb-2 flex flex-wrap items-center gap-2">
        <h2 id="theme-h" class="text-lg">Theme</h2>
        <span class="flex-1"></span>
        <Button size="sm" variant="ghost" icon="folder" onclick={openThemesFolder}>Themes folder</Button>
        <Button size="sm" variant="ghost" icon="download" onclick={importTheme}>Import theme...</Button>
        <Button size="sm" variant="ghost" icon="restart" onclick={reloadThemes}>Reload</Button>
      </div>
      <p class="mb-3 text-sm text-muted">
        Themes are JSON files. Put your own (or one someone shared) in the themes folder; a file named like a built-in one replaces it.
        "Make an editable copy" writes the current theme there with every colour spelled out.
      </p>
      <div class="grid grid-cols-3 gap-3" role="radiogroup" aria-labelledby="theme-h">
        {#each themes.state?.themes ?? [] as t (t.id)}
          {const active = $derived(config.prefs.theme === t.id)}
          <button
            type="button"
            role="radio"
            aria-checked={active}
            disabled={savingPrefs}
            style={themeStyle(t)}
            class="flex flex-col gap-2 rounded-panel border bg-surface p-3 text-left transition-colors {active
              ? 'border-accent'
              : 'border-line hover:border-faint'}"
            onclick={() => !active && savePrefs({ theme: t.id })}
          >
            <span class="flex gap-1.5" aria-hidden="true">
              <span class="h-5 flex-1 rounded-ctl bg-sidebar"></span>
              <span class="h-5 flex-1 rounded-ctl bg-card"></span>
              <span class="size-5 rounded-full bg-accent"></span>
              <span class="size-5 rounded-full bg-ok"></span>
              <span class="size-5 rounded-full bg-danger"></span>
            </span>
            <span class="flex items-center gap-2 font-medium text-fg">
              {t.name}
              {#if !t.builtin}<span class="rounded-full bg-card-hi px-1.5 text-xs font-normal text-muted">{t.replacesBuiltin ? 'edited' : 'yours'}</span>{/if}
            </span>
            {#if t.description}<span class="text-xs text-muted">{t.description}</span>{/if}
            {#if t.author && t.author !== 'Pilotlight'}<span class="text-xs text-faint">by {t.author}</span>{/if}
          </button>
        {/each}
      </div>
      {#if current}
        <p class="mt-3 flex flex-wrap items-center gap-2 text-sm text-muted">
          <span>{current.name}{current.path ? ` comes from ${current.path}` : ' is built in'}.</span>
          {#if current.path}<Button size="sm" variant="ghost" onclick={() => open(current.path!)}>Show file</Button>{/if}
          <Button size="sm" variant="ghost" icon="copy" onclick={() => copyTheme(current.id)}>Make an editable copy</Button>
        </p>
      {/if}
      {#if current}
        {const issues = $derived(contrastIssues(current.colors))}
        {#if issues.length}
          <p class="mt-2 flex items-start gap-2 text-sm text-warn" role="status">
            <Icon name="alert" size={14} class="mt-0.5 shrink-0" />
            <span>
              {current.name} is hard to read in places. {issues
                .map((i) => `${i.text} on ${i.on} is ${(Math.floor(i.ratio * 10) / 10).toFixed(1)}:1`)
                .join(', ')} (needs {MIN_TEXT_RATIO}:1).
            </span>
          </p>
        {/if}
      {/if}
      {#each themes.state?.errors ?? [] as e (e.file)}
        <p class="mt-2 flex items-start gap-2 text-sm text-danger"><Icon name="alert" size={14} class="mt-0.5 shrink-0" /><span><span class="mono">{e.file}</span>: {e.error}</span></p>
      {/each}
    </section>

    <section aria-labelledby="folders-h">
      <h2 id="folders-h" class="mb-2 text-lg">Folders</h2>
      <ul class="divide-y divide-line overflow-hidden rounded-panel border border-line bg-card">
        {#each folders as f (f.label)}
          <li class="flex items-center gap-4 px-4 py-2.5">
            <div class="min-w-0 flex-1">
              <p>{f.label}</p>
              <p class="mono truncate text-xs text-faint" title={f.path}>{f.path}</p>
            </div>
            <Button size="sm" icon="folder" onclick={() => open(f.path)} aria-label="Open {f.label} folder">Open</Button>
          </li>
        {/each}
      </ul>
    </section>

    <section aria-labelledby="manifests-h">
      <h2 id="manifests-h" class="mb-2 text-lg">Service manifests</h2>
      <p class="mb-3 max-w-prose text-muted">
        Edit a manifest in the services folder, then reload to pick up the change without restarting Pilotlight.
      </p>
      <Button icon="restart" disabled={reloading} onclick={reload}>Reload manifests</Button>
    </section>
  </div>
{/if}

<MysqlResetDialog open={resetOpen} onclose={() => (resetOpen = false)} ondone={(c) => (config = c)} />
