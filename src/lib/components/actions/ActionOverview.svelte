<script lang="ts">
  import { SECTION_LABEL as label } from '../../ui';
  import { describeGuard, passesText, STEP_KIND_INFO, stepKind, stepTitle } from '../../actionsMeta';
  import { api, errorMessage } from '../../api';
  import { actions } from '../../stores/actions.svelte';
  import { blankSchedule, schedules } from '../../stores/schedules.svelte';
  import { services } from '../../stores/services.svelte';
  import { sites } from '../../stores/sites.svelte';
  import { toasts } from '../../stores/toasts.svelte';
  import type { ActionDef, ActionInfo, ActionOffer, ActionStep, ActionTarget } from '../../types';
  import Button from '../Button.svelte';
  import Icon from '../Icon.svelte';
  import MoreMenu, { type MenuItem } from '../MoreMenu.svelte';

  /** An action you read and run; Customise / Edit opens the builder. */
  interface Props {
    info: ActionInfo & { def: ActionDef };
    onedit: () => void;
    onduplicate: (def: ActionDef) => void;
    onremoved: (list: ActionInfo[]) => void;
  }
  let { info, onedit, onduplicate, onremoved }: Props = $props();

  const def = $derived(info.def);
  const SOURCE = { builtin: 'Built in', user: 'Yours', override: 'Edited built-in' } as const;
  const SCOPE_CHIP = { global: 'Runs on Pilotlight', site: 'Runs on a site', service: 'Runs on a service' } as const;

  // ---- run it here ----
  const siteList = $derived(sites.state?.sites ?? []);
  let trySite = $state('');
  let tryService = $state('');
  $effect(() => {
    if (!sites.state) void sites.refresh();
  });
  $effect(() => {
    if (!trySite && siteList[0]) trySite = siteList[0].name;
    if (!tryService) tryService = def.service || services.list[0]?.name || '';
  });
  const target = $derived<ActionTarget>(def.scope === 'site' ? { site: trySite } : def.scope === 'service' ? { service: def.service || tryService } : {});
  const where = $derived(
    def.scope === 'site'
      ? (siteList.find((s) => s.name === trySite)?.domain ?? trySite)
      : def.scope === 'service'
        ? (services.list.find((s) => s.name === target.service)?.label ?? '')
        : '',
  );

  /** The offer for the picked target: says whether it runs there, and why not. */
  let offer = $state<ActionOffer | null | undefined>(undefined);
  $effect(() => {
    const t = target;
    const id = info.id;
    void actions.version; // re-check after saves and runs
    if (def.scope === 'site' && !t.site) {
      offer = undefined;
      return;
    }
    let stale = false;
    api.actionOffers(t).then(
      (list) => {
        if (!stale) offer = list.find((o) => o.id === id) ?? null;
      },
      () => {
        if (!stale) offer = null;
      },
    );
    return () => (stale = true);
  });

  function run() {
    if (!offer) toasts.push('info', info.hidden ? 'It is hidden; show it again to run it' : 'It is not offered there');
    else actions.request(offer, target, where);
  }

  /** Opens the schedule editor on this action, for the picked site or service. */
  function schedule() {
    schedules.edit({
      ...blankSchedule(def.scope === 'site' ? trySite || null : null),
      label: def.label,
      service: def.scope === 'service' ? (target.service ?? null) : null,
      run: { kind: 'action', action: info.id, inputs: {} },
      when: { kind: 'cron', expr: '0 * * * *' },
    });
  }

  // ---- the ⋯ menu ----
  async function copyToml() {
    try {
      const text = await api.actionToToml(def);
      await navigator.clipboard.writeText(`# ${info.id}.toml\n${text}`);
      toasts.push('success', 'Copied the TOML: paste it into Import on another PC, or save it as a file');
    } catch (e) {
      toasts.push('error', `Copy: ${errorMessage(e)}`);
    }
  }
  async function remove() {
    try {
      const list = info.source === 'builtin' ? await api.setActionHidden(info.id, !info.hidden) : await api.deleteAction(info.id);
      toasts.push(
        'success',
        info.source === 'builtin' ? (info.hidden ? `${def.label} is shown again` : `${def.label} is hidden`) : info.source === 'override' ? 'Built-in restored' : `Deleted ${def.label}`,
      );
      actions.version++;
      onremoved(list);
    } catch (e) {
      toasts.push('error', errorMessage(e));
    }
  }
  const menu = $derived<MenuItem[]>([
    { label: 'Duplicate', icon: 'plus', onclick: () => onduplicate({ ...structuredClone($state.snapshot(def) as ActionDef), label: `${def.label} (copy)` }) },
    { label: 'Copy TOML', icon: 'copy', onclick: copyToml },
    info.source === 'builtin'
      ? { label: info.hidden ? 'Show it again' : 'Hide it', onclick: remove }
      : info.source === 'override'
        ? { label: 'Restore the built-in', icon: 'restart', onclick: remove }
        : { label: 'Delete', icon: 'trash', danger: true, onclick: remove },
  ]);

  // ---- the read view ----
  function kindNote(s: ActionStep): string {
    const k = stepKind(s);
    if (k === 'run') return s.cwd ? `in ${s.cwd}` : def.scope === 'site' ? 'in the site folder' : 'in the stack root';
    if (k === 'script') return 'PowerShell script';
    return `${STEP_KIND_INFO[k].label} step`;
  }
  function heading(s: ActionStep): string {
    const k = stepKind(s);
    if (s.label) return s.label;
    if (k === 'run') return 'Run a command';
    if (k === 'script') return `Run ${s.script}.ps1`;
    return stepTitle(s);
  }

  let toml = $state<string | null>(null);
  async function loadToml(e: Event) {
    if ((e.currentTarget as HTMLDetailsElement).open && toml === null) {
      try {
        toml = await api.actionToToml(def);
      } catch (err) {
        toml = `# ${errorMessage(err)}`;
      }
    }
  }
  const field = 'h-control-md rounded-ctl border border-line bg-surface px-2.5 text-fg';
  </script>

<article class="flex flex-col gap-5">
  <header class="flex flex-wrap items-start gap-3">
    <div class="flex min-w-0 flex-1 flex-col gap-1.5">
      {#if def.group}<span class="text-sm text-muted">{def.group}</span>{/if}
      <div class="flex flex-wrap items-center gap-2">
        <h2 class="text-2xl">{def.label}</h2>
        <span class="rounded-full bg-card-hi px-2.5 py-0.5 text-xs text-muted">{SCOPE_CHIP[def.scope]}{def.scope === 'service' && def.service ? `: ${services.list.find((s) => s.name === def.service)?.label ?? def.service}` : ''}</span>
        <span class="rounded-full bg-card-hi px-2.5 py-0.5 text-xs text-muted">{SOURCE[info.source]}</span>
        {#if def.pinned}<span class="rounded-full bg-accent-dim px-2.5 py-0.5 text-xs text-accent">Pinned in Tools</span>{/if}
        {#if info.hidden}<span class="rounded-full bg-card-hi px-2.5 py-0.5 text-xs text-muted">Hidden</span>{/if}
      </div>
      {#if def.description}<p class="max-w-[60ch] text-pretty text-muted">{def.description}</p>{/if}
    </div>
    <div class="flex gap-2">
      <Button icon="pencil" onclick={onedit}>{info.source === 'builtin' ? 'Customise' : 'Edit'}</Button>
      <MoreMenu label="More: duplicate, copy TOML, {info.source === 'user' ? 'delete' : info.source === 'override' ? 'restore' : 'hide'}" items={menu} />
    </div>
  </header>

  {#if info.problems.length}
    <ul class="flex flex-col gap-1 rounded-ctl border border-danger/40 bg-danger-dim px-3 py-2 text-sm text-danger">
      {#each info.problems as p (p)}<li>{p}</li>{/each}
    </ul>
  {/if}

  <section aria-label="Run" class="flex flex-wrap items-center gap-3 rounded-panel border border-accent/30 bg-accent-dim/40 px-4 py-3">
    {#if def.scope === 'site'}
      <label for="run-on" class="text-muted">Run on</label>
      <select id="run-on" class="{field} min-w-52" bind:value={trySite}>
        {#each siteList as s (s.name)}<option value={s.name}>{s.domain}</option>{/each}
      </select>
    {:else if def.scope === 'service' && !def.service}
      <label for="run-on" class="text-muted">Run on</label>
      <select id="run-on" class="{field} min-w-44" bind:value={tryService}>
        {#each services.list as s (s.name)}<option value={s.name}>{s.label}</option>{/each}
      </select>
    {/if}
    <Button variant="primary" icon="play" disabled={!offer || !offer.available || (def.scope === 'site' && !trySite)} onclick={run}>
      Run{where && !(def.scope === 'site' || (def.scope === 'service' && !def.service)) ? ` on ${where}` : ''}
    </Button>
    <Button
      icon="clock"
      disabled={info.hidden || info.problems.length > 0 || (def.scope === 'site' && !trySite)}
      title={info.hidden ? 'Show it again to schedule it' : 'Run it every hour, daily, weekly...'}
      onclick={schedule}>Run on a schedule…</Button
    >
    <span class="min-w-0 flex-1 text-sm text-pretty {offer && !offer.available ? 'text-danger' : 'text-muted'}" role="status">
      {#if def.scope === 'site' && !siteList.length}
        There are no sites to run it on yet.
      {:else if offer === null}
        {info.hidden ? 'Hidden, so it is not offered anywhere.' : 'Not offered here.'}
      {:else if offer && !offer.available}
        Not available{where ? ` on ${where}` : ''}: {offer.reason}
      {:else if def.when?.length}
        Offered when: {def.when.map(describeGuard).join(', ')}.
      {:else}
        {def.scope === 'site' ? 'Offered on every site.' : def.scope === 'service' ? 'Offered on the service card.' : 'Offered in the command palette.'}
      {/if}
    </span>
  </section>

  <section aria-labelledby="what-h" class="flex flex-col gap-2.5">
    <h3 id="what-h" class="text-base">What it does</h3>
    <ol class="flex flex-col">
      {#each def.steps as s, i (i)}
        {const passes = $derived(passesText(s, (n) => services.list.find((x) => x.name === n)?.label ?? n))}
        {const last = $derived(i === def.steps.length - 1)}
        <li class="flex gap-3.5">
          <div class="flex flex-col items-center">
            <span class="mono flex size-7 shrink-0 items-center justify-center rounded-full bg-card-hi text-sm text-muted">{i + 1}</span>
            {#if !last}<span aria-hidden="true" class="my-1 w-0.5 flex-1 bg-line"></span>{/if}
          </div>
          <div class="flex min-w-0 flex-1 flex-col gap-1.5 {last ? '' : 'pb-5'}">
            <div class="flex flex-wrap items-baseline gap-2">
              <span class="font-semibold">{heading(s)}</span>
              <span class="text-xs text-muted">{kindNote(s)}</span>
            </div>
            {#if stepKind(s) === 'run'}
              <code class="mono block overflow-x-auto rounded-ctl border border-line bg-surface px-3 py-2 text-sm whitespace-nowrap text-fg select-text">{s.run?.trim()}</code>
            {:else if stepKind(s) === 'open'}
              <code class="mono block overflow-x-auto rounded-ctl border border-line bg-surface px-3 py-2 text-sm whitespace-nowrap text-fg select-text">{s.open}</code>
            {/if}
            {#if s.only_if?.length}
              <div class="flex flex-wrap items-center gap-1.5">
                <span class="text-sm text-muted">Only when</span>
                {#each s.only_if as g (g)}<span class="rounded-full border border-line px-2 py-px text-xs text-fg/80">{describeGuard(g)}</span>{/each}
              </div>
            {/if}
            <div class="flex flex-wrap items-center gap-x-4 gap-y-1 text-sm">
              {#if passes.length}
                <span class="flex items-start gap-1.5 text-ok"><Icon name="check" size={14} class="mt-0.5 shrink-0" />Passes when {passes.join(', and ')}</span>
              {/if}
              <span class="text-muted">{s.on_fail === 'continue' ? 'If it fails, the action carries on' : 'If it fails, the action stops'}</span>
            </div>
          </div>
        </li>
      {/each}
    </ol>
  </section>

  <section class="grid grid-cols-[repeat(auto-fit,minmax(13rem,1fr))] gap-2.5">
    <div class="rounded-panel border border-line px-3.5 py-3">
      <span class={label}>Offered when</span>
      <p class="mt-1">{def.when?.length ? def.when.map(describeGuard).join(', ') : def.scope === 'site' ? 'Any site' : 'Always'}</p>
    </div>
    <div class="rounded-panel border border-line px-3.5 py-3">
      <span class={label}>Asks for</span>
      <p class="mt-1 {def.inputs?.length ? '' : 'text-muted'}">
        {def.inputs?.length ? def.inputs.map((x) => x.label || x.id).join(', ') : 'Nothing, it runs straight away'}
      </p>
      {#if def.confirm}<p class="mt-1 text-sm text-muted">Asks you to confirm first</p>{/if}
    </div>
    <div class="rounded-panel border border-line px-3.5 py-3">
      <span class={label}>File</span>
      <p class="mono mt-1 truncate text-sm text-muted" title={info.path ?? ''}>{info.id}.toml</p>
    </div>
  </section>

  <details class="border-t border-line pt-3" ontoggle={loadToml}>
    <summary class="cursor-pointer text-muted hover:text-fg">View the TOML</summary>
    <pre class="mono mt-2 max-h-80 overflow-auto rounded-ctl border border-line bg-surface p-3 text-xs text-muted select-text">{toml ?? 'Loading...'}</pre>
  </details>
</article>
