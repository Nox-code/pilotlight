<script lang="ts">
  import { tick } from 'svelte';
  import { api, errorMessage, isCmdError, on } from '../api';
  import { sites } from '../stores/sites.svelte';
  import { toasts } from '../stores/toasts.svelte';
  import type { NewSiteCheck, NewSiteDatabase, NewSiteEnv, NewSiteFix, NewSiteReport, NewSiteTemplate } from '../types';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';
  import Icon from './Icon.svelte';
  import MysqlResetDialog from './MysqlResetDialog.svelte';

  interface Props {
    open: boolean;
    onclose: () => void;
  }
  let { open, onclose }: Props = $props();

  const TEMPLATES: { id: NewSiteTemplate; label: string; blurb: string }[] = [
    { id: 'blank', label: 'Blank PHP', blurb: 'A folder with public/index.php' },
    { id: 'laravel', label: 'Laravel', blurb: 'composer create-project laravel/laravel' },
    { id: 'react', label: 'Laravel + React', blurb: 'Starter kit with Inertia, auth and Tailwind' },
    { id: 'vue', label: 'Laravel + Vue', blurb: 'Starter kit with Inertia, auth and Tailwind' },
    { id: 'livewire', label: 'Laravel + Livewire', blurb: 'Starter kit with Livewire, auth and Tailwind' },
    { id: 'wordpress', label: 'WordPress', blurb: 'Latest from wordpress.org, with a MySQL database' },
    { id: 'symfony', label: 'Symfony', blurb: 'composer create-project symfony/skeleton' },
    { id: 'composer', label: 'Composer package', blurb: 'create-project any package, e.g. cakephp/app' },
  ];
  /** Suggestions for the Composer package field. */
  const PACKAGES = [
    'cakephp/app',
    'codeigniter4/appstarter',
    'craftcms/craft',
    'drupal/recommended-project',
    'laminas/laminas-mvc-skeleton',
    'slim/slim-skeleton',
    'statamic/statamic',
    'yiisoft/yii2-app-basic',
  ];
  /** Mirrors parse_package in new_site.rs (the backend has the last word). */
  const PACKAGE_RE = /^[a-z0-9]([a-z0-9._-]*[a-z0-9])?\/[a-z0-9]([a-z0-9._-]*[a-z0-9])?(:[A-Za-z0-9 .*^~<>=|,@_][A-Za-z0-9 .*^~<>=|,@_-]*)?$/;

  let env = $state<NewSiteEnv | null>(null);
  let envError = $state<string | null>(null);
  let checking = $state(false);
  let fixing = $state<string | null>(null);

  let name = $state('');
  let nameCheck = $state<NewSiteCheck | null>(null);
  let template = $state<NewSiteTemplate>('laravel');
  let database = $state<NewSiteDatabase>('sqlite');
  let buildAssets = $state(false);
  let pkg = $state('');
  // the MySQL login fix
  let loginUser = $state('root');
  let loginPassword = $state('');
  let resetOpen = $state(false);

  let phase = $state<'form' | 'running' | 'done'>('form');
  let step = $state('');
  let lines = $state<string[]>([]);
  let report = $state<NewSiteReport | null>(null);
  let failure = $state<string | null>(null);
  let outEl = $state<HTMLPreElement>();

  async function loadEnv() {
    checking = true;
    envError = null;
    try {
      env = await api.newSitePreflight();
    } catch (e) {
      envError = errorMessage(e);
    } finally {
      checking = false;
    }
  }

  // fresh checks each time the dialog opens
  $effect(() => {
    if (open && phase === 'form') void loadEnv();
  });

  $effect(() => {
    const fix = env?.checks.find((c) => c.fix?.kind === 'mysqlLogin')?.fix;
    if (fix?.kind === 'mysqlLogin') loginUser = fix.user;
  });

  // name check, debounced
  $effect(() => {
    const n = name.trim();
    if (!open || !n) {
      nameCheck = null;
      return;
    }
    const t = setTimeout(async () => {
      try {
        const c = await api.checkSiteName(n);
        if (name.trim() === n) nameCheck = c;
      } catch {
        nameCheck = null;
      }
    }, 200);
    return () => clearTimeout(t);
  });

  const LARAVEL: NewSiteTemplate[] = ['laravel', 'react', 'vue', 'livewire'];
  const isLaravel = $derived(LARAVEL.includes(template));
  const isKit = $derived(isLaravel && template !== 'laravel');
  const pkgOk = $derived(PACKAGE_RE.test(pkg.trim()));

  const DATABASES: { id: NewSiteDatabase; label: string }[] = [
    { id: 'sqlite', label: 'SQLite (a file in the project)' },
    { id: 'mysql', label: 'MySQL' },
    { id: 'pgsql', label: 'PostgreSQL' },
  ];

  /** Mirrors gates_for in new_site.rs. */
  function gatesFor(t: NewSiteTemplate, db: NewSiteDatabase, assets: boolean): string[] {
    const g = ['all'];
    if (t === 'blank') return g;
    if (t === 'wordpress') return [...g, 'php', 'wp', 'wpdb'];
    if (t === 'symfony') return [...g, 'php', 'php82', 'composer'];
    if (t === 'composer') return [...g, 'php', 'composer'];
    g.push('php', 'php82', 'composer', db);
    if (t !== 'laravel') g.push('kit');
    if (assets || t !== 'laravel') g.push('assets');
    return g;
  }
  const failing = (gates: string[]) =>
    (env?.checks ?? []).filter((c) => c.level === 'fail' && c.gates.some((g) => gates.includes(g)));
  const reasonFor = (gates: string[]) => failing(gates)[0];

  // the database is not the template's fault: its fix shows once the template is picked
  const templateBlock = (t: NewSiteTemplate) => reasonFor(gatesFor(t, 'sqlite', false).filter((g) => g !== 'sqlite' && g !== 'wpdb'));
  // a database option is greyed out only for a reason with no fix here (not installed, say);
  // a stopped server stays pickable, so its Start button shows below
  const dbBlock = (db: NewSiteDatabase) => failing([db]).find((c) => !c.fix);
  const assetsBlock = $derived(reasonFor(['assets']));

  // keep the choices on something that works when the checks change
  $effect(() => {
    if (!env) return;
    if (templateBlock(template)) template = TEMPLATES.find((t) => !templateBlock(t.id))?.id ?? 'blank';
    if (isLaravel && dbBlock(database)) database = DATABASES.find((d) => !dbBlock(d.id))?.id ?? 'sqlite';
    if (assetsBlock) buildAssets = false;
  });

  const gates = $derived(gatesFor(template, database, buildAssets));
  const blockers = $derived(failing(gates));
  /** Problems and warnings that matter for what is picked (a database with a fix stays pickable,
   * so its fix shows once it is chosen). */
  const relevant = $derived((env?.checks ?? []).filter((c) => c.level !== 'ok' && c.gates.some((g) => gates.includes(g))));
  const okChecks = $derived((env?.checks ?? []).filter((c) => c.level === 'ok' && c.gates.some((g) => gates.includes(g))));
  const canCreate = $derived(
    !!env && !checking && nameCheck?.level === 'ok' && blockers.length === 0 && !fixing && (template !== 'composer' || pkgOk),
  );

  async function applyFix(c: NewSiteCheck, fix: NewSiteFix) {
    fixing = c.id;
    try {
      if (fix.kind === 'mysqlLogin') {
        await api.setPrefs({ mysqlUser: loginUser.trim() || 'root', mysqlPassword: loginPassword });
        loginPassword = '';
      } else if (fix.kind === 'startMysql') {
        await api.startDatabaseServer('mysql');
      } else if (fix.kind === 'startPostgres') {
        await api.startDatabaseServer('postgresql');
      } else if (fix.kind === 'enableExtension') {
        await api.setPhpExtension(fix.folder, fix.name, true);
        toasts.push('success', `Enabled ${fix.name} in php.ini`);
      } else {
        await api.createPhpIni(fix.folder, 'development');
        toasts.push('success', 'Created php.ini');
      }
      await loadEnv();
    } catch (e) {
      toasts.push('error', `Fix: ${errorMessage(e)}`);
    } finally {
      fixing = null;
    }
  }

  async function create() {
    phase = 'running';
    step = 'Starting';
    lines = [];
    failure = null;
    report = null;
    const unlisten = await on.newSiteProgress(async (p) => {
      if (p.step) step = p.step;
      if (p.line !== null) {
        lines.push(p.line);
        if (lines.length > 2000) lines.splice(0, lines.length - 2000);
        await tick();
        outEl?.scrollTo({ top: outEl.scrollHeight });
      }
    });
    try {
      report = await api.createSite({
        name: name.trim(),
        template,
        database,
        buildAssets,
        package: template === 'composer' ? pkg.trim() : null,
      });
      phase = 'done';
      await sites.refresh();
      // vhost + hosts entry (Windows asks for permission when hosts changes)
      await sites.apply();
    } catch (e) {
      failure = isCmdError(e) && e.kind === 'cancelled' ? 'Cancelled; the half-made folder was removed.' : errorMessage(e);
      phase = 'done';
    } finally {
      unlisten();
    }
  }

  function close() {
    if (phase === 'running') return;
    phase = 'form';
    name = '';
    nameCheck = null;
    report = null;
    failure = null;
    lines = [];
    onclose();
  }

  const levelClass = { ok: 'text-ok', warn: 'text-warn', fail: 'text-danger' } as const;
</script>

<Dialog {open} title="New site" onclose={close} width="44rem" dismissable={phase !== 'running'}>
  {#if phase === 'form'}
    <div class="flex flex-col gap-4">
      <div class="flex flex-col gap-1.5">
        <label for="new-site-name" class="text-sm text-muted">Name</label>
        <div class="flex items-center gap-2">
          <!-- svelte-ignore a11y_autofocus -->
          <input
            id="new-site-name"
            class="mono h-control-md w-64 rounded-ctl border border-line bg-surface px-3 text-fg placeholder:text-faint"
            placeholder="my-app"
            spellcheck="false"
            autocomplete="off"
            autofocus
            bind:value={name}
            oninput={() => (name = name.toLowerCase().replace(/[\s_.]+/g, '-'))}
          />
          {#if nameCheck}
            <span class="min-w-0 truncate text-sm {nameCheck.level === 'ok' ? 'mono text-ok' : 'text-danger'}">{nameCheck.detail}</span>
          {:else if env}
            <span class="mono truncate text-sm text-faint">{env.dir}\&lt;name&gt;</span>
          {/if}
        </div>
      </div>

      {#if envError}
        <p class="text-sm text-danger">Could not check this PC: {envError}</p>
      {/if}

      <fieldset class="flex flex-col gap-1.5">
        <legend class="mb-1.5 text-sm text-muted">Start from</legend>
        <div class="grid grid-cols-2 gap-2">
          {#each TEMPLATES as t (t.id)}
            {const block = $derived(env ? templateBlock(t.id) : undefined)}
            <label
              class="flex cursor-pointer flex-col gap-0.5 rounded-ctl border px-3 py-2 transition-colors
                {template === t.id ? 'border-accent bg-accent-dim' : 'border-line hover:border-faint'}
                {block || !env ? 'cursor-not-allowed opacity-50' : ''}"
              title={block ? `${block.label}: ${block.detail}` : undefined}
            >
              <span class="flex items-center gap-2">
                <input type="radio" class="accent-accent" name="template" value={t.id} bind:group={template} disabled={!!block || !env} />
                <span class="font-medium">{t.label}</span>
              </span>
              <span class="pl-5 text-xs text-faint">{block ? `Needs ${block.label}` : t.blurb}</span>
            </label>
          {/each}
        </div>
      </fieldset>

      {#if template === 'composer'}
        <div class="flex flex-col gap-1.5">
          <label for="new-site-package" class="text-sm text-muted">Package</label>
          <div class="flex items-center gap-2">
            <input
              id="new-site-package"
              class="mono h-control-md w-80 rounded-ctl border border-line bg-surface px-3 text-fg placeholder:text-faint"
              placeholder="vendor/package or vendor/package:^2.0"
              spellcheck="false"
              autocomplete="off"
              list="new-site-packages"
              bind:value={pkg}
            />
            {#if pkg.trim() && !pkgOk}
              <span class="text-sm text-danger">use vendor/name in lowercase</span>
            {/if}
          </div>
          <datalist id="new-site-packages">
            {#each PACKAGES as p (p)}<option value={p}></option>{/each}
          </datalist>
          <span class="text-xs text-faint">Runs composer create-project with it. Pilotlight serves public\ or web\ when the project has one.</span>
        </div>
      {:else if template === 'wordpress'}
        <p class="text-sm text-muted">
          Creates the MySQL database {name.trim() ? name.trim().replace(/-/g, '_') : '<name>'} and writes wp-config.php; you pick the
          site title and admin user in the browser.
        </p>
      {/if}

      {#if isLaravel}
        <div class="flex flex-wrap items-center gap-x-5 gap-y-2">
          <span class="text-sm text-muted">Database</span>
          {#each DATABASES as d (d.id)}
            {const block = $derived(dbBlock(d.id))}
            <label class="flex items-center gap-1.5 text-sm {block ? 'opacity-50' : ''}" title={block ? `${block.label}: ${block.detail}` : undefined}>
              <input type="radio" class="accent-accent" name="database" value={d.id} bind:group={database} disabled={!!block} />
              {d.label}
            </label>
          {/each}
        </div>
        <label class="flex items-center gap-2 text-sm {assetsBlock && !isKit ? 'opacity-50' : ''}">
          <input
            type="checkbox"
            class="size-4 accent-accent"
            checked={isKit || buildAssets}
            disabled={isKit || !!assetsBlock}
            onchange={(e) => (buildAssets = e.currentTarget.checked)}
          />
          Install npm packages and build the assets
          {#if isKit}<span class="text-xs text-faint">(the starter kits need it)</span>{/if}
        </label>
      {/if}

      <section class="flex flex-col gap-1.5 rounded-ctl border border-line bg-surface/50 px-3 py-2.5" aria-label="Checks">
        <div class="flex items-center justify-between">
          <span class="text-sm text-muted">
            {#if checking}
              Checking what this PC can build...
            {:else if blockers.length}
              {blockers.length} problem{blockers.length === 1 ? '' : 's'} to fix first
            {:else}
              Ready{env?.php && template !== 'blank' ? `, using PHP ${env.php}` : ''}
            {/if}
          </span>
          <Button size="sm" variant="ghost" icon="restart" disabled={checking} onclick={loadEnv}>Check again</Button>
        </div>
        {#each relevant as c (c.id)}
          {const blocking = $derived(blockers.includes(c))}
          <div class="flex items-start gap-2 text-sm">
            <span class="mt-0.5 {blocking ? levelClass.fail : levelClass[c.level === 'fail' ? 'warn' : c.level]}">
              <Icon name={blocking ? 'x' : 'alert'} size={14} />
            </span>
            <span class="min-w-0 flex-1"><span class="font-medium">{c.label}</span> <span class="text-muted">{c.detail}</span></span>
            {#if c.fix && c.fix.kind !== 'mysqlLogin'}
              {const fix = $derived(c.fix)}
              <Button size="sm" disabled={fixing !== null} onclick={() => applyFix(c, fix)}>
                {fixing === c.id
                  ? fix.kind === 'startMysql' || fix.kind === 'startPostgres'
                    ? 'Starting...'
                    : 'Fixing...'
                  : fix.kind === 'enableExtension'
                    ? `Enable ${fix.name}`
                    : fix.kind === 'startMysql'
                      ? 'Start MySQL'
                      : fix.kind === 'startPostgres'
                        ? 'Start PostgreSQL'
                        : 'Create php.ini'}
              </Button>
            {/if}
          </div>
          {#if c.fix?.kind === 'mysqlLogin'}
            {const fix = $derived(c.fix)}
            <form
              class="flex flex-wrap items-center gap-2 pl-6 text-sm"
              onsubmit={(e) => {
                e.preventDefault();
                void applyFix(c, fix);
              }}
            >
              <input
                class="mono h-8 w-28 rounded-ctl border border-line bg-surface px-2 text-fg"
                bind:value={loginUser}
                aria-label="MySQL user"
                spellcheck="false"
                autocomplete="off"
              />
              <input
                type="password"
                class="mono h-8 w-44 rounded-ctl border border-line bg-surface px-2 text-fg placeholder:text-faint"
                bind:value={loginPassword}
                aria-label="MySQL password"
                placeholder="password"
                autocomplete="off"
              />
              <Button size="sm" type="submit" disabled={fixing !== null}>{fixing === c.id ? 'Checking...' : 'Save and check'}</Button>
              <Button size="sm" variant="ghost" disabled={fixing !== null} onclick={() => (resetOpen = true)}>Forgot it? Reset</Button>
              <span class="w-full text-xs text-faint">Saved in Settings and written to the new site's .env.</span>
            </form>
          {/if}
        {/each}
        {#if okChecks.length}
          <p class="text-xs text-faint">
            <Icon name="check" size={12} class="inline text-ok" />
            {okChecks.map((c) => c.detail).join(' · ')}
          </p>
        {/if}
      </section>
    </div>
  {:else}
    <div class="flex flex-col gap-3">
      {#if phase === 'running'}
        <p class="flex items-center gap-2" role="status"><span class="size-2 animate-pulse rounded-full bg-accent"></span> {step}...</p>
      {:else if report}
        <p class="flex items-center gap-2 text-ok"><Icon name="check" size={16} /> Created {report.domain} in {Math.round(report.millis / 1000)} s</p>
        {#if report.note}
          <p class="text-sm text-muted">{report.note}</p>
        {/if}
        {#each report.warnings as w (w)}
          <p class="flex items-start gap-2 text-sm text-warn"><Icon name="alert" size={14} class="mt-0.5" /> {w}</p>
        {/each}
      {:else if failure}
        <p class="text-danger">{failure}</p>
      {/if}
      {#if lines.length}
        <pre
          bind:this={outEl}
          class="mono h-72 overflow-auto rounded-ctl border border-line bg-surface px-3 py-2 text-xs whitespace-pre-wrap text-muted">{lines.join('\n')}</pre>
      {/if}
    </div>
  {/if}

  {#snippet footer()}
    {#if phase === 'form'}
      <Button variant="ghost" onclick={close}>Cancel</Button>
      <Button variant="primary" icon="plus" disabled={!canCreate} onclick={create}>Create {name.trim() ? `${name.trim()}.${env?.tld ?? ''}` : 'site'}</Button>
    {:else if phase === 'running'}
      <Button variant="danger" onclick={() => api.cancelNewSite()}>Cancel</Button>
    {:else}
      {#if report}
        {const r = $derived(report)}
        <Button variant="ghost" icon="folder" onclick={() => api.openPath(r.path)}>Folder</Button>
        <Button icon="external" onclick={() => api.openSite(r.name).catch((e) => toasts.push('error', errorMessage(e)))}>Open site</Button>
      {:else}
        <Button variant="ghost" onclick={() => (phase = 'form')}>Back</Button>
      {/if}
      <Button variant="primary" onclick={close}>Close</Button>
    {/if}
  {/snippet}
</Dialog>

<MysqlResetDialog open={resetOpen} onclose={() => (resetOpen = false)} ondone={() => void loadEnv()} />
