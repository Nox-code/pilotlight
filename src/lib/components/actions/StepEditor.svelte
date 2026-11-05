<script lang="ts">
  import { checksSummary, STEP_KINDS, stepKind, stepTitle, type StepKind } from '../../actionsMeta';
  import { services } from '../../stores/services.svelte';
  import type { ActionScope, ActionStep, ScriptInfo } from '../../types';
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
    onmove: (delta: number) => void;
    onremove: () => void;
  }
  let { step = $bindable(), index, count, scope, scripts, vars, onmove, onremove }: Props = $props();

  const kind = $derived(stepKind(step));
  let openChecks = $state(false);
  let cmdEl = $state<HTMLInputElement>();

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
    if (k === 'check') openChecks = true;
  }

  const verb = $derived((step.service ?? '').split(' ')[0] || 'start');
  const svcName = $derived((step.service ?? '').split(' ').slice(1).join(' '));
  const setService = (v: string, n: string) => (step.service = `${v} ${n}`.trim());

  function insert(name: string) {
    const token = `{${name}}`;
    const el = cmdEl;
    const cur = step.run ?? '';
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

  const e = $derived(step.expect ?? {});
  function expect<K extends keyof NonNullable<ActionStep['expect']>>(k: K, v: NonNullable<ActionStep['expect']>[K]) {
    step.expect = { ...(step.expect ?? {}), [k]: v };
  }
  const exitText = $derived((e.exit ?? []).join(', '));
</script>

<li class="flex flex-col gap-2.5 rounded-ctl border border-line bg-card px-3 py-2.5">
  <div class="flex items-center gap-2">
    <span class="mono flex size-6 shrink-0 items-center justify-center rounded-full bg-card-hi text-xs text-muted">{index + 1}</span>
    <div class="flex rounded-ctl border border-line" role="radiogroup" aria-label="Step type">
      {#each STEP_KINDS as k (k.kind)}
        <button
          type="button"
          role="radio"
          aria-checked={kind === k.kind}
          class="px-2 py-0.5 text-xs transition-colors first:rounded-l-ctl last:rounded-r-ctl {kind === k.kind ? 'bg-accent-dim text-accent' : 'text-muted hover:text-fg'}"
          onclick={() => setKind(k.kind)}>{k.label}</button
        >
      {/each}
    </div>
    <span class="mono min-w-0 flex-1 truncate text-xs text-faint">{stepTitle(step).trim()}</span>
    <button type="button" class="rounded p-1 text-faint hover:text-fg disabled:opacity-30" aria-label="Move up" disabled={index === 0} onclick={() => onmove(-1)}><Icon name="up" size={14} /></button>
    <button type="button" class="rounded p-1 text-faint hover:text-fg disabled:opacity-30" aria-label="Move down" disabled={index === count - 1} onclick={() => onmove(1)}><Icon name="down" size={14} /></button>
    <button type="button" class="rounded p-1 text-faint hover:text-danger disabled:opacity-30" aria-label="Remove step" disabled={count === 1} onclick={onremove}><Icon name="trash" size={14} /></button>
  </div>

  {#if kind === 'run'}
    <div class="flex items-center gap-2">
      <span class="mono text-sm text-faint">&gt;</span>
      <input
        bind:this={cmdEl}
        class="mono h-8 min-w-0 flex-1 rounded-ctl border border-line bg-surface px-2 text-sm placeholder:text-faint"
        placeholder={scope === 'site' ? 'php artisan migrate --force' : 'composer self-update'}
        spellcheck="false"
        aria-label="Command"
        value={(step.run ?? '').trim() === '' ? '' : step.run}
        oninput={(ev) => (step.run = ev.currentTarget.value || ' ')}
      />
      <select
        class="h-8 w-28 rounded-ctl border border-line bg-surface px-1 text-xs text-muted"
        aria-label="Insert a placeholder"
        value=""
        onchange={(ev) => {
          if (ev.currentTarget.value) insert(ev.currentTarget.value);
          ev.currentTarget.value = '';
        }}
      >
        <option value="">Insert {'{…}'}</option>
        {#each vars as v (v.name)}<option value={v.name}>{v.name}{v.help ? ` · ${v.help}` : ''}</option>{/each}
      </select>
    </div>
    <p class="text-xs text-faint">Runs in cmd.exe with the stack's PHP, Composer, MySQL and Node first on PATH. Quote paths: <span class="mono">"{'{site.path}'}"</span>.</p>
  {:else if kind === 'script'}
    <select class="h-8 rounded-ctl border border-line bg-surface px-2 text-sm" aria-label="Script" bind:value={step.script}>
      {#each scripts as s (s.name)}<option value={s.name}>{s.name}{s.description ? ` · ${s.description}` : ''}</option>{/each}
      {#if !scripts.some((s) => s.name === step.script)}<option value={step.script}>{step.script} (missing)</option>{/if}
    </select>
  {:else if kind === 'service'}
    <div class="flex items-center gap-2">
      <select class="h-8 rounded-ctl border border-line bg-surface px-2 text-sm" aria-label="Service action" value={verb} onchange={(ev) => setService(ev.currentTarget.value, svcName)}>
        <option value="start">Start</option><option value="stop">Stop</option><option value="restart">Restart</option>
      </select>
      <select class="h-8 rounded-ctl border border-line bg-surface px-2 text-sm" aria-label="Service" value={svcName} onchange={(ev) => setService(verb, ev.currentTarget.value)}>
        {#if scope === 'service'}<option value={'{service.name}'}>this service</option>{/if}
        {#each services.list as s (s.name)}<option value={s.name}>{s.label}</option>{/each}
      </select>
      <span class="text-xs text-faint">Kiln waits until it is {verb === 'stop' ? 'stopped' : 'running'}.</span>
    </div>
  {:else if kind === 'open'}
    <input class="mono h-8 rounded-ctl border border-line bg-surface px-2 text-sm" aria-label="URL or folder" spellcheck="false" bind:value={step.open} />
  {/if}

  <div class="grid grid-cols-[7rem_1fr] items-center gap-x-3 gap-y-2 text-sm">
    <label class="text-muted" for="step-{index}-label">Label</label>
    <input id="step-{index}-label" class="h-7 rounded-ctl border border-line bg-surface px-2" placeholder={stepTitle({ ...step, label: '' }).trim() || 'optional'} bind:value={step.label} />

    <span class="text-muted">Run only if</span>
    <GuardList values={step.only_if} onchange={(v) => (step.only_if = v)} empty="always runs" />

    <span class="text-muted">If it fails</span>
    <div class="flex items-center gap-4">
      <label class="flex items-center gap-1.5"><input type="radio" class="accent-accent" value="stop" checked={(step.on_fail ?? 'stop') === 'stop'} onchange={() => (step.on_fail = 'stop')} /> Stop the action</label>
      <label class="flex items-center gap-1.5"><input type="radio" class="accent-accent" value="continue" checked={step.on_fail === 'continue'} onchange={() => (step.on_fail = 'continue')} /> Carry on</label>
    </div>
  </div>

  <div class="rounded-ctl border border-line bg-surface/60">
    <button type="button" class="flex w-full items-center gap-2 px-2.5 py-1.5 text-left text-sm" aria-expanded={openChecks} onclick={() => (openChecks = !openChecks)}>
      <span class="transition-transform {openChecks ? 'rotate-90' : ''}"><Icon name="chevron" size={12} /></span>
      <span class="text-muted">Success when</span>
      <span class="min-w-0 flex-1 truncate text-xs text-ok">{checksSummary(step) || 'nothing to check yet'}</span>
    </button>
    {#if openChecks}
      <div class="grid grid-cols-[9rem_1fr] items-center gap-x-3 gap-y-2 border-t border-line px-2.5 py-2.5 text-sm">
        {#if kind === 'run' || kind === 'script'}
          <label class="text-muted" for="step-{index}-exit">Exit codes</label>
          <div class="flex items-center gap-3">
            <input
              id="step-{index}-exit"
              class="mono h-7 w-32 rounded-ctl border border-line bg-surface px-2 disabled:opacity-40"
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
                    .filter((n) => Number.isInteger(n)),
                )}
            />
            <label class="flex items-center gap-1.5 text-xs text-muted"><input type="checkbox" class="accent-accent" checked={!!e.any_exit} onchange={(ev) => expect('any_exit', ev.currentTarget.checked)} /> Any exit code</label>
          </div>
          <label class="text-muted" for="step-{index}-has">Output contains</label>
          <StringList id="step-{index}-has" values={e.output_has} onchange={(v) => expect('output_has', v)} placeholder="Syntax OK" />
          <label class="text-muted" for="step-{index}-lacks">Output never has</label>
          <StringList id="step-{index}-lacks" values={e.output_lacks} onchange={(v) => expect('output_lacks', v)} placeholder="SQLSTATE" />
        {/if}
        <label class="text-muted" for="step-{index}-files">Files exist</label>
        <StringList id="step-{index}-files" values={e.files} onchange={(v) => expect('files', v)} placeholder="vendor/autoload.php" />
        <label class="text-muted" for="step-{index}-url">URL answers</label>
        <input id="step-{index}-url" class="mono h-7 rounded-ctl border border-line bg-surface px-2 placeholder:text-faint" placeholder={scope === 'site' ? '{site.url}' : 'http://localhost'} spellcheck="false" value={e.url ?? ''} oninput={(ev) => expect('url', ev.currentTarget.value)} />
        <label class="text-muted" for="step-{index}-port">Port listening</label>
        <input id="step-{index}-port" type="number" min="0" max="65535" class="mono h-7 w-28 rounded-ctl border border-line bg-surface px-2" value={e.port || ''} oninput={(ev) => expect('port', Number(ev.currentTarget.value) || 0)} />
        <label class="text-muted" for="step-{index}-wait">{kind === 'service' ? 'Wait up to' : 'Keep checking for'}</label>
        <span class="flex items-center gap-2"><input id="step-{index}-wait" type="number" min="0" class="mono h-7 w-20 rounded-ctl border border-line bg-surface px-2" placeholder={kind === 'service' ? '60' : '10'} value={e.wait || ''} oninput={(ev) => expect('wait', Number(ev.currentTarget.value) || 0)} /> <span class="text-xs text-faint">seconds</span></span>
        {#if kind !== 'service' && kind !== 'check' && kind !== 'open'}
          <label class="text-muted" for="step-{index}-timeout">Time limit</label>
          <span class="flex items-center gap-2"><input id="step-{index}-timeout" type="number" min="0" class="mono h-7 w-20 rounded-ctl border border-line bg-surface px-2" placeholder="300" value={step.timeout || ''} oninput={(ev) => (step.timeout = Number(ev.currentTarget.value) || 0)} /> <span class="text-xs text-faint">seconds, then it is stopped and fails</span></span>
          <label class="text-muted" for="step-{index}-cwd">Folder</label>
          <input id="step-{index}-cwd" class="mono h-7 rounded-ctl border border-line bg-surface px-2 placeholder:text-faint" placeholder={scope === 'site' ? 'the site folder' : 'the stack root'} spellcheck="false" bind:value={step.cwd} />
        {/if}
      </div>
    {/if}
  </div>
</li>
