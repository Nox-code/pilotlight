<script lang="ts">
  import { onMount } from 'svelte';
  import ActionRunDialog from './lib/components/ActionRunDialog.svelte';
  import Button from './lib/components/Button.svelte';
  import Icon, { type IconName } from './lib/components/Icon.svelte';
  import IconButton from './lib/components/IconButton.svelte';
  import { SECTION_LABEL } from './lib/ui';
  import PilotlightLogo from './lib/components/PilotlightLogo.svelte';
  import NotificationsPanel from './lib/components/NotificationsPanel.svelte';
  import NukeDialog from './lib/components/NukeDialog.svelte';
  import ProfilesDialog from './lib/components/ProfilesDialog.svelte';
  import PhpSwitchDialog from './lib/components/PhpSwitchDialog.svelte';
  import ScheduleEditor from './lib/components/ScheduleEditor.svelte';
  import Toasts from './lib/components/Toasts.svelte';
  import UpdateBanner from './lib/components/UpdateBanner.svelte';
  import { api, on } from './lib/api';
  import { themes } from './lib/themes.svelte';
  import CommandPalette from './lib/palette/CommandPalette.svelte';
  import { mail } from './lib/stores/mail.svelte';
  import { monitor } from './lib/stores/monitor.svelte';
  import { nav, type View } from './lib/stores/nav.svelte';
  import { schedules } from './lib/stores/schedules.svelte';
  import { profiles } from './lib/stores/profiles.svelte';
  import { services } from './lib/stores/services.svelte';
  import { updates } from './lib/stores/updates.svelte';
  import Actions from './views/Actions.svelte';
  import Dashboard from './views/Dashboard.svelte';
  import Databases from './views/Databases.svelte';
  import Doctor from './views/Doctor.svelte';
  import Logs from './views/Logs.svelte';
  import Mail from './views/Mail.svelte';
  import Monitor from './views/Monitor.svelte';
  import Php from './views/Php.svelte';
  import Config from './views/Config.svelte';
  import History from './views/History.svelte';
  import Certificates from './views/Certificates.svelte';
  import Schedules from './views/Schedules.svelte';
  import Settings from './views/Settings.svelte';
  import Setup from './views/Setup.svelte';
  import Sites from './views/Sites.svelte';
  import Help from './views/Help.svelte';
  import { VIEW_DOC } from './lib/help/docs';
  import { errorMessage } from './lib/api';
  import { toasts } from './lib/stores/toasts.svelte';

  type Item = { view: View; label: string; icon: IconName };
  /** The sidebar, by what people do with it. Settings and Help sit apart at the bottom. */
  const groups: { label: string | null; items: Item[] }[] = [
    {
      label: 'Run',
      items: [
        { view: 'dashboard', label: 'Dashboard', icon: 'dashboard' },
        { view: 'sites', label: 'Sites', icon: 'globe' },
        { view: 'databases', label: 'Databases', icon: 'database' },
        { view: 'mail', label: 'Mail', icon: 'mail' },
        { view: 'actions', label: 'Actions', icon: 'bolt' },
        { view: 'schedules', label: 'Schedules', icon: 'clock' },
      ],
    },
    {
      label: 'Diagnose',
      items: [
        { view: 'monitor', label: 'Monitor', icon: 'monitor' },
        { view: 'logs', label: 'Logs', icon: 'logs' },
        { view: 'doctor', label: 'Doctor', icon: 'checkup' },
      ],
    },
    {
      label: 'Configure',
      items: [
        { view: 'php', label: 'PHP', icon: 'php' },
        { view: 'config', label: 'Config', icon: 'file' },
        { view: 'certificates', label: 'Certificates', icon: 'shield' },
        { view: 'setup', label: 'Setup', icon: 'download' },
      ],
    },
    {
      label: null,
      items: [
        { view: 'settings', label: 'Settings', icon: 'settings' },
        { view: 'help', label: 'Help', icon: 'help' },
      ],
    },
  ];
  const items: Item[] = groups.flatMap((g) => g.items);
  /** Any service running (Pilotlight's or adopted): lights the logo. */
  const anyRunning = $derived(services.statuses.some((s) => s.state === 'running' || s.state === 'external'));
  /** The sidebar entry of the current page: History is opened from Config and belongs to it. */
  const entry = $derived(nav.view === 'history' ? 'config' : nav.view);
  const title = $derived(nav.view === 'history' ? 'Config history' : (items.find((i) => i.view === nav.view)?.label ?? ''));

  // on a short window the sidebar scrolls: keep the current page's entry in sight
  let navEl = $state<HTMLElement>();
  $effect(() => {
    void nav.view;
    navEl?.querySelector('[aria-current="page"]')?.scrollIntoView({ block: 'nearest' });
  });

  onMount(() => {
    void monitor.init(); // app-lifetime listener: palette and PHP view need laragonRunning
    const stopMail = mail.start();
    const ready = services.init();
    const schedReady = schedules.init(); // app-lifetime: failure alerts arrive on any page
    const profReady = profiles.init(); // app-lifetime: tray switches report on any page
    // the monthly CA bundle check runs in the background and reports only when it replaced the file
    const cacertReady = on.cacertUpdated((s) => toasts.push('info', `${s.message} The old one is backed up at ${s.backup}.`));
    // first run / broken root: land on Setup, which can create a stack folder or install into one
    api.getConfig().then(
      (c) => {
        void themes.apply(c.prefs.theme).catch(() => {});
        toasts.setLimit(c.prefs.notifyHistory);
        updates.applyPrefs(c.prefs);
        if (!c.rootValid) nav.go('setup');
      },
      () => {},
    );
    return () => {
      stopMail();
      void ready.then((unlisten) => unlisten());
      void schedReady.then((unlisten) => unlisten());
      void profReady.then((unlisten) => unlisten());
      void cacertReady.then((unlisten) => unlisten());
    };
  });

  function onKeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault();
      nav.togglePalette();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="grid h-screen grid-cols-[13rem_minmax(0,1fr)] grid-rows-[minmax(0,1fr)] bg-surface">
  <aside class="flex min-h-0 flex-col border-r border-line bg-sidebar">
    <div class="px-3 pt-3 pb-4">
      <button
        type="button"
        class="flex w-full items-center gap-2.5 rounded-ctl px-2 py-2 text-left transition-colors duration-150 hover:bg-card-hi"
        title="Dashboard"
        aria-label="Pilotlight, go to the Dashboard"
        onclick={() => nav.go('dashboard')}
      >
        <PilotlightLogo lit={anyRunning} />
        <span class="text-xl font-semibold tracking-tight">Pilotlight</span>
      </button>
    </div>

    <nav bind:this={navEl} class="flex min-h-0 flex-1 flex-col gap-0.5 overflow-y-auto px-3 pb-2" aria-label="Main">
      {#each groups as group, gi (gi)}
        {#if group.label}
          <p class="mt-3 mb-1 px-3 {SECTION_LABEL} first:mt-0">{group.label}</p>
        {:else}
          <div class="my-2 border-t border-line" role="presentation"></div>
        {/if}
        {#each group.items as item (item.view)}
          <button
            type="button"
            class="relative flex h-row shrink-0 items-center gap-3 rounded-ctl px-3 text-base transition-colors duration-150 {entry === item.view
              ? 'bg-card text-fg before:absolute before:inset-y-2 before:-left-3 before:w-[3px] before:rounded-r before:bg-accent'
              : 'text-muted hover:bg-card/60 hover:text-fg'}"
            aria-current={entry === item.view ? 'page' : undefined}
            onclick={() => nav.go(item.view)}
          >
            <Icon name={item.icon} size={17} />
            {item.label}
            {#if item.view === 'schedules' && schedules.state?.schedules.some((x) => x.failing && !x.def.paused)}
              <span class="ml-auto size-2 rounded-full bg-danger" title="A schedule is failing"></span>
            {/if}
            {#if item.view === 'mail' && mail.unread}
              <span class="ml-auto min-w-5 rounded-full bg-accent px-1.5 text-center text-xs font-semibold text-surface" title="{mail.unread} unread in Mailpit">
                {mail.unread > 99 ? '99+' : mail.unread}
              </span>
            {/if}
          </button>
        {/each}
      {/each}
    </nav>
  </aside>

  <div class="flex min-h-0 flex-col">
    <header class="flex h-14 shrink-0 items-center justify-between border-b border-line px-6">
      <h1 class="text-xl">{title}</h1>
      <div class="flex items-center gap-2">
        <Button
          variant="ghost"
          icon="terminal"
          title="Open a terminal with the stack's PHP, Composer and MySQL on PATH"
          onclick={() => api.openTerminal().catch((e) => toasts.push('error', `Terminal: ${errorMessage(e)}`))}
        >
          Terminal
        </Button>
        <Button variant="ghost" icon="search" onclick={() => nav.togglePalette()}>
          Commands
          <kbd class="rounded border border-line px-1 text-xs font-normal text-faint">Ctrl K</kbd>
        </Button>
        {#if nav.view !== 'help'}
          <IconButton icon="help" label="Help for the {title} page" title="Help for this page" onclick={() => nav.openHelp(VIEW_DOC[nav.view])} />
        {/if}
        <IconButton
          icon="bell"
          label={toasts.unseen.length ? `Notifications, ${toasts.unseen.length} new` : 'Notifications'}
          title="Notifications"
          active={toasts.panelOpen}
          aria-expanded={toasts.panelOpen}
          onclick={() => toasts.toggle()}
        >
          {#if toasts.unseen.length}
            <span
              class="absolute -top-0.5 -right-0.5 min-w-4 rounded-full px-1 text-center text-xs leading-4 font-semibold text-surface {toasts.unseenErrors
                ? 'bg-danger'
                : 'bg-accent'}"
            >
              {toasts.unseen.length > 99 ? '99+' : toasts.unseen.length}
            </span>
          {/if}
        </IconButton>
      </div>
    </header>

    <!-- relative: hidden (sr-only) labels are absolute, and would otherwise stretch the window -->
    <main class="relative min-h-0 flex-1 overflow-auto p-6">
      {#if updates.showBanner}<div class="mb-5"><UpdateBanner /></div>{/if}
      {#if nav.view === 'dashboard'}
        <Dashboard />
      {:else if nav.view === 'sites'}
        <Sites />
      {:else if nav.view === 'databases'}
        <Databases />
      {:else if nav.view === 'mail'}
        <Mail />
      {:else if nav.view === 'actions'}
        <Actions />
      {:else if nav.view === 'schedules'}
        <Schedules />
      {:else if nav.view === 'monitor'}
        <Monitor />
      {:else if nav.view === 'logs'}
        <Logs />
      {:else if nav.view === 'php'}
        <Php />
      {:else if nav.view === 'config'}
        <Config />
      {:else if nav.view === 'history'}
        <History />
      {:else if nav.view === 'setup'}
        <Setup />
      {:else if nav.view === 'doctor'}
        <Doctor />
      {:else if nav.view === 'certificates'}
        <Certificates />
      {:else if nav.view === 'help'}
        <Help />
      {:else}
        <Settings />
      {/if}
    </main>
  </div>
</div>

<CommandPalette />
<ActionRunDialog />
<NukeDialog />
<ProfilesDialog />
<PhpSwitchDialog />
<ScheduleEditor />
<NotificationsPanel />
<Toasts />
