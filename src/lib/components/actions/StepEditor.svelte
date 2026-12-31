<script lang="ts">
  import { untrack } from 'svelte';
  import { checksSummary, describeGuard, STEP_KIND_INFO, STEP_KINDS, stepKind, stepTitle, type StepKind } from '../../actionsMeta';
  import { services } from '../../stores/services.svelte';
  import type { ActionExpect, ActionScope, ActionStep, ScriptInfo } from '../../types';
  import Icon from '../Icon.svelte';
  import GuardList from './GuardList.svelte';
  import StringList from './StringList.svelte';

  interface Props {
    step: ActionStep;
    index: number;
    count: number;
    scope: ActionScope;
    scripts: ScriptInfo[];
    vars: { name: string; help: string }[];
    /** Validation problems for this step, without the "step N:" prefix. */
    problems: string[];
    open: boolean;
    onmove: (delta: number) => void;
    onremove: () => void;
  }
  let { step = $bindable(), index, count, scope, scripts, vars, problems, open = $bindable(), onmove, onremove }: Props = $props();

  const kind = $derived(stepKind(step));
  const n = $derived(index + 1);
  let cmdEl = $state<HTMLInputElement>();
  let optionsOpen = $state(false);

  function setKind(k: StepKind) {
    const keep = { label: step.label, cwd: step.cwd, only_if: step.only_if, timeout: step.timeout, on_fail: step.on_fail, expect: step.expect };
    // an empty command would read back as a check step, so a new one holds a space until typed
    const body: Partial<ActionStep> =
      k === 'run'
        ? { run: ' ' }
        : k === 'script'
          ? { script: scripts[0]?.name ?? 'my-script' }
          : k === 'service'
            ? { service: scope === 'service' ? 'restart {service.name}' : 'start mysql' }
            : k === 'open'
              ? { open: scope === 'site' ? '{site.url}' : '{root}' }
              : {};
    step = { ...keep, ...body };
    if (k === 'check' && !step.expect?.url && !step.expect?.port && !step.expect?.files?.length) {
      step.expect = { ...(step.expect ?? {}), url: scope === 'site' ? '{site.url}' : '' };
      added = new Set([...added, 'url']);
    }
  }

  const verb = $derived((step.service ?? '').split(' ')[0] || 'start');
  const svcName = $derived((step.service ?? '').split(' ').slice(1).join(' '));
  const setService = (v: string, name: string) => (step.service = `${v} ${name}`.trim());

  /** A few placeholders worth one click: inputs first, then the scope's own. */
  const quick = $derived(
    [...vars.filter((v) => v.name.startsWith('input.')), ...vars.filter((v) => v.name.startsWith('site.') || v.name.startsWith('service.')), ...vars.filter((v) => v.name === 'php')].slice(0, 6),
  );
  function insert(name: string) {
    const token = `{${name}}`;
    const el = cmdEl;
    const cur = (step.run ?? '').trim() === '' ? '' : (step.run ?? '');
    if (!el) {
      step.run = cur + token;
      return;
    }
    const at = el.selectionStart ?? cur.length;
    step.run = cur.slice(0, at) + token + cur.slice(el.selectionEnd ?? at);
    queueMicrotask(() => {
      el.focus();
      el.setSelectionRange(at + token.length, at + token.length);
    });
  }

  // ---- checks ----
  const e = $derived(step.expect ?? {});
  function expect<K extends keyof ActionExpect>(k: K, v: ActionExpect[K]) {
    step.expect = { ...(step.expect ?? {}), [k]: v };
  }
  type CheckKey = 'output_has' | 'output_lacks' | 'files' | 'url' | 'port' | 'wait';
  const CHECKS: { key: CheckKey; label: string; for: StepKind[] }[] = [
    { key: 'url', label: 'A URL answers', for: ['run', 'script', 'service', 'open', 'check'] },
    { key: 'files', label: 'Files exist', for: ['run', 'script', 'service', 'open', 'check'] },
    { key: 'port', label: 'A port is listening', for: ['run', 'script', 'service', 'open', 'check'] },
    { key: 'output_has', label: 'The output contains', for: ['run', 'script'] },
    { key: 'output_lacks', label: 'The output never has', for: ['run', 'script'] },
    { key: 'wait', label: 'Keep checking for a while', for: ['run', 'script', 'open', 'check'] },
  ];
  /** Checks added in this session but still empty (so their row stays visible). */
  let added = $state(new Set<CheckKey>());
  const isSet = (k: CheckKey) => {
    const v = e[k];
    return Array.isArray(v) ? v.length > 0 : !!v;
  };
  // a check that has a value keeps its row while you clear and retype it
  $effect(() => {
    const keys = CHECKS.filter((c) => isSet(c.key) && !untrack(() => added.has(c.key))).map((c) => c.key);
    if (keys.length) added = new Set([...untrack(() => added), ...keys]);
  });
  const shownChecks = $derived(CHECKS.filter((c) => c.for.includes(kind) && (isSet(c.key) || added.has(c.key))));
  const addable = $derived(CHECKS.filter((c) => c.for.includes(kind) && !isSet(c.key) && !added.has(c.key)));
  let addOpen = $state(false);
  let addRoot = $state<HTMLDivElement>();
  function addCheck(k: CheckKey) {
    added = new Set([...added, k]);
    addOpen = false;
    if (k === 'url' && !e.url && scope === 'site') expect('url', '{site.url}');
    if (k === 'wait' && !e.wait) expect('wait', 10);
  }
  function dropCheck(k: CheckKey) {
    const next = new Set(added);
    next.delete(k);
    added = next;
    const x = { ...(step.expect ?? {}) };
    delete x[k];
    step.expect = x;
  }
  const exitText = $derived((e.exit ?? []).join(', '));

  const optionsSummary = $derived(
    [
      step.only_if?.length ? `only if ${step.only_if.map(describeGuard).join(', ')}` : 'always runs',
      step.on_fail === 'continue' ? 'carries on if it fails' : 'stops the action if it fails',
      ...(kind === 'run' || kind === 'script' ? [step.timeout ? `${step.timeout} s limit` : '5 min limit', step.cwd ? `in ${step.cwd}` : scope === 'site' ? 'site folder' : 'stack root'] : []),
    ].join(' · '),
  );

  /** The backend's wording, made specific to this step where it is vague. */
  const shownProblems = $derived(
    problems.map((p) =>
      p.startsWith('set exactly one of') ? (kind === 'check' ? 'Add something to check: a URL, a port or files.' : 'This step needs a command, script, service or address.') : p,
    ),
  );

  const field = 'h-control-md rounded-ctl border border-line bg-surface px-2.5 text-sm text-fg placeholder:text-faint';
  const small = 'h-8 rounded-ctl border border-line bg-surface px-2 text-sm text-fg placeholder:text-faint';
  const iconBtn = 'flex size-8 items-center justify-center rounded-ctl text-muted transition-colors hover:bg-card-hi hover:text-fg disabled:opacity-30';
</script>

<svelte:window onclick={(ev) => addOpen && addRoot && !addRoot.contains(ev.target as Node) && (addOpen = false)} />

<li id="step-{n}" class="scroll-mt-4 rounded-panel border bg-sidebar {problems.length ? 'border-danger/60' : open ? 'border-accent/40' : 'border-line'}">
  {#if !open}
    <button type="button" class="flex w-full items-center gap-3 px-3.5 py-3 text-left" aria-expanded="false" onclick={() => (open = true)}>
      <span class="mono flex size-6.5 shrink-0 items-center justify-center rounded-full bg-card-hi text-xs text-muted">{n}</span>
      <span class="shrink-0 rounded-full bg-card-hi px-2 py-px text-xs text-muted">{STEP_KIND_INFO[kind].label}</span>
      <span class="min-w-32 flex-1 truncate font-semibold {kind === 'run' && !step.label ? 'mono text-sm font-normal' : ''}">{stepTitle(step).trim() || 'Empty command'}</span>
      {#if problems.length}
        <span class="flex shrink-0 items-center gap-1.5 text-sm text-danger"><Icon name="alert" size={14} />{shownProblems.length === 1 ? shownProblems[0] : `${shownProblems.length} problems`}</span>
      {:else}
        {#if step.only_if?.length}<span class="hidden min-w-0 shrink truncate text-sm text-muted lg:inline">only if {step.only_if.map(describeGuard).join(', ')}</span>{/if}
        {#if checksSummary(step)}<span class="hidden max-w-64 min-w-0 shrink truncate text-sm text-ok md:inline">{checksSummary(step)}</span>{/if}
      {/if}
      <Icon name="chevron" size={14} class="shrink-0 text-muted" />
    </button>
  {:else}
    <div class="flex items-center gap-2 border-b border-line px-3.5 py-2.5">
      <span class="mono flex size-6.5 shrink-0 items-center justify-center rounded-full bg-accent-dim text-xs text-accent">{n}</span>
      <label class="sr-only" for="step-{n}-kind">Step type</label>
      <select id="step-{n}-kind" class="{small} w-32" value={kind} onchange={(ev) => setKind(ev.currentTarget.value as StepKind)}>
        {#each STEP_KINDS as k (k.kind)}<option value={k.kind}>{k.label}</option>{/each}
      </select>
      <label class="sr-only" for="step-{n}-label">Step name</label>
      <input
        id="step-{n}-label"
        class="h-8 min-w-0 flex-1 rounded-ctl border border-transparent bg-transparent px-2 text-sm text-fg placeholder:text-muted hover:border-line focus:border-line"
        placeholder={kind === 'run' ? 'Name it (optional)' : stepTitle({ ...step, label: '' }).trim()}
        bind:value={step.label}
      />
      <button type="button" class={iconBtn} aria-label="Move step {n} up" disabled={index === 0} onclick={() => onmove(-1)}><Icon name="up" size={14} /></button>
      <button type="button" class={iconBtn} aria-label="Move step {n} down" disabled={index === count - 1} onclick={() => onmove(1)}><Icon name="down" size={14} /></button>
      <button type="button" class="{iconBtn} hover:text-danger" aria-label="Remove step {n}" disabled={count === 1} onclick={onremove}><Icon name="trash" size={14} /></button>
      <button type="button" class="ml-1 h-8 rounded-ctl px-2.5 text-sm text-accent hover:bg-card-hi" aria-label="Fold step {n}" aria-expanded="true" onclick={() => (open = false)}>Done</button>
    </div>

    <div class="flex flex-col gap-4 p-3.5">
      {#if kind === 'run'}
        <div class="flex flex-col gap-1.5">
          <label for="step-{n}-cmd" class="text-sm text-fg/80">Command</label>
          <div class="flex gap-2">
            <input
              bind:this={cmdEl}
              id="step-{n}-cmd"
              class="mono {field} min-w-0 flex-1"
              placeholder={scope === 'site' ? 'php artisan migrate --force' : 'composer self-update'}
              spellcheck="false"
              value={(step.run ?? '').trim() === '' ? '' : step.run}
              oninput={(ev) => (step.run = ev.currentTarget.value || ' ')}
            />
            <select
              class="mono {field} w-36 text-muted"
              aria-label="Insert a placeholder"
              value=""
              onchange={(ev) => {
                if (ev.currentTarget.value) insert(ev.currentTarget.value);
                ev.currentTarget.value = '';
              }}
            >
              <option value="">{'{ }'} Insert</option>
              {#each vars as v (v.name)}<option value={v.name}>{v.name}{v.help ? ` · ${v.help}` : ''}</option>{/each}
            </select>
          </div>
          {#if quick.length}
            <div class="flex flex-wrap items-center gap-1.5">
              <span class="text-xs text-muted">Click to insert</span>
              {#each quick as v (v.name)}
                <button type="button" class="mono h-6 rounded-full border border-line px-2 text-xs text-fg/80 transition-colors hover:border-faint hover:text-fg" title={v.help} onclick={() => insert(v.name)}>{`{${v.name}}`}</button>
              {/each}
            </div>
          {/if}
          <p class="text-xs text-muted">
            Runs in cmd.exe {scope === 'site' ? 'in the site folder' : 'in the stack root'}, with the stack's PHP, Composer, MySQL and Node on PATH. Quote paths: <span class="mono">"{'{site.path}'}"</span>.
          </p>
        </div>
      {:else if kind === 'script'}
        <div class="flex flex-col gap-1.5">
          <label for="step-{n}-script" class="text-sm text-fg/80">Script</label>
          <select id="step-{n}-script" class="{field} max-w-md" bind:value={step.script}>
            {#each scripts as s (s.name)}<option value={s.name}>{s.name}{s.description ? ` · ${s.description}` : ''}</option>{/each}
            {#if !scripts.some((s) => s.name === step.script)}<option value={step.script}>{step.script} (missing)</option>{/if}
          </select>
        </div>
      {:else if kind === 'service'}
        <div class="flex flex-wrap items-center gap-2">
          <select class={field} aria-label="Service action" value={verb} onchange={(ev) => setService(ev.currentTarget.value, svcName)}>
            <option value="start">Start</option><option value="stop">Stop</option><option value="restart">Restart</option>
          </select>
          <select class={field} aria-label="Service" value={svcName} onchange={(ev) => setService(verb, ev.currentTarget.value)}>
            {#if scope === 'service'}<option value={'{service.name}'}>this service</option>{/if}
            {#each services.list as s (s.name)}<option value={s.name}>{s.label}</option>{/each}
            {#if svcName && svcName !== '{service.name}' && !services.list.some((s) => s.name === svcName)}<option value={svcName}>{svcName} (not set up)</option>{/if}
          </select>
          <span class="text-sm text-muted">Pilotlight waits until it is {verb === 'stop' ? 'stopped' : 'running'}.</span>
        </div>
      {:else if kind === 'open'}
        <div class="flex flex-col gap-1.5">
          <label for="step-{n}-open" class="text-sm text-fg/80">URL or folder</label>
          <input id="step-{n}-open" class="mono {field} max-w-xl" spellcheck="false" bind:value={step.open} />
        </div>
      {/if}

      <div class="flex flex-col gap-2">
        <span class="text-sm text-fg/80">Passes when</span>
        <div class="grid grid-cols-[minmax(9rem,auto)_1fr_auto] items-center gap-x-3 gap-y-2 text-sm">
          {#if kind === 'run' || kind === 'script'}
            <label class="text-muted" for="step-{n}-exit">It exits with</label>
            <div class="flex flex-wrap items-center gap-3">
              <input
                id="step-{n}-exit"
                class="mono {small} w-28 disabled:opacity-40"
                placeholder="0"
                disabled={e.any_exit}
                value={exitText}
                onchange={(ev) =>
                  expect(
                    'exit',
                    ev.currentTarget.value
                      .split(/[,\s]+/)
                      .filter(Boolean)
                      .map(Number)
                      .filter((x) => Number.isInteger(x)),
                  )}
              />
              <label class="flex items-center gap-1.5 text-muted"><input type="checkbox" class="accent-accent" checked={!!e.any_exit} onchange={(ev) => expect('any_exit', ev.currentTarget.checked)} /> any exit code</label>
            </div>
            <span></span>
          {:else if kind === 'service'}
            <label class="text-muted" for="step-{n}-wait">Wait up to</label>
            <span class="flex items-center gap-2"><input id="step-{n}-wait" type="number" min="0" class="mono {small} w-20" placeholder="60" value={e.wait || ''} oninput={(ev) => expect('wait', Number(ev.currentTarget.value) || 0)} /> <span class="text-muted">seconds</span></span>
            <span></span>
          {/if}
          {#each shownChecks as c (c.key)}
            <label class="text-muted" for="step-{n}-{c.key}">{c.label}</label>
            {#if c.key === 'output_has' || c.key === 'output_lacks' || c.key === 'files'}
              <StringList id="step-{n}-{c.key}" values={e[c.key]} onchange={(v) => expect(c.key, v)} placeholder={c.key === 'files' ? 'vendor/autoload.php' : c.key === 'output_has' ? 'Syntax OK' : 'SQLSTATE'} />
            {:else if c.key === 'url'}
              <input id="step-{n}-url" class="mono {small}" placeholder={scope === 'site' ? '{site.url}' : 'http://localhost'} spellcheck="false" value={e.url ?? ''} oninput={(ev) => expect('url', ev.currentTarget.value)} />
            {:else if c.key === 'port'}
              <input id="step-{n}-port" type="number" min="0" max="65535" class="mono {small} w-28" value={e.port || ''} oninput={(ev) => expect('port', Number(ev.currentTarget.value) || 0)} />
            {:else}
              <span class="flex items-center gap-2"><input id="step-{n}-wait" type="number" min="0" class="mono {small} w-20" placeholder="10" value={e.wait || ''} oninput={(ev) => expect('wait', Number(ev.currentTarget.value) || 0)} /> <span class="text-muted">seconds</span></span>
            {/if}
            <button type="button" class="{iconBtn} size-7 hover:text-danger" aria-label="Remove the check: {c.label}" onclick={() => dropCheck(c.key)}><Icon name="x" size={13} /></button>
          {/each}
        </div>
        {#if addable.length}
          <div class="relative self-start" bind:this={addRoot}>
            <button type="button" class="h-control-sm rounded-full border border-dashed border-faint px-3 text-sm text-fg/80 transition-colors hover:text-fg" aria-expanded={addOpen} onclick={() => (addOpen = !addOpen)}>+ Add a check</button>
            {#if addOpen}
              <div role="menu" aria-label="Checks" class="absolute left-0 z-20 mt-1 flex min-w-56 flex-col gap-0.5 rounded-panel border border-line bg-card p-1 shadow-lg">
                {#each addable as c (c.key)}
                  <button type="button" role="menuitem" class="rounded-ctl px-2.5 py-1.5 text-left text-sm hover:bg-card-hi" onclick={() => addCheck(c.key)}>{c.label}</button>
                {/each}
              </div>
            {/if}
          </div>
        {/if}
      </div>

      <div class="flex flex-col gap-2.5 border-t border-card-hi pt-3">
        <div class="flex flex-wrap items-center gap-2">
          <span class="text-sm text-fg/80">Options</span>
          <span class="min-w-0 flex-1 text-sm text-muted">{optionsSummary}</span>
          <button type="button" class="rounded-ctl px-2 py-1 text-sm text-accent hover:bg-card-hi" aria-expanded={optionsOpen} onclick={() => (optionsOpen = !optionsOpen)}>{optionsOpen ? 'Done' : 'Change'}</button>
        </div>
        {#if optionsOpen}
          <div class="grid grid-cols-[8rem_1fr] items-center gap-x-3 gap-y-2.5 text-sm">
            <span class="text-muted">Run only if</span>
            <GuardList values={step.only_if} onchange={(v) => (step.only_if = v)} empty="always runs" />
            <span class="text-muted">If it fails</span>
            <div class="flex items-center gap-4">
              <label class="flex items-center gap-1.5"><input type="radio" class="accent-accent" name="step-{n}-fail" checked={(step.on_fail ?? 'stop') === 'stop'} onchange={() => (step.on_fail = 'stop')} /> Stop the action</label>
              <label class="flex items-center gap-1.5"><input type="radio" class="accent-accent" name="step-{n}-fail" checked={step.on_fail === 'continue'} onchange={() => (step.on_fail = 'continue')} /> Carry on</label>
            </div>
            {#if kind === 'run' || kind === 'script'}
              <label class="text-muted" for="step-{n}-timeout">Time limit</label>
              <span class="flex items-center gap-2"><input id="step-{n}-timeout" type="number" min="0" class="mono {small} w-20" placeholder="300" value={step.timeout || ''} oninput={(ev) => (step.timeout = Number(ev.currentTarget.value) || 0)} /> <span class="text-muted">seconds, then it is stopped and fails</span></span>
              <label class="text-muted" for="step-{n}-cwd">Folder</label>
              <input id="step-{n}-cwd" class="mono {small}" placeholder={scope === 'site' ? 'the site folder' : 'the stack root'} spellcheck="false" bind:value={step.cwd} />
            {/if}
          </div>
        {/if}
      </div>

      {#if problems.length}
        <ul class="flex flex-col gap-0.5 text-sm text-danger" role="alert">
          {#each shownProblems as p (p)}<li class="flex items-start gap-1.5"><Icon name="alert" size={14} class="mt-0.5 shrink-0" />{p}</li>{/each}
        </ul>
      {/if}
    </div>
  {/if}
</li>
