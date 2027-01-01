<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { blankDef, idFromLabel, newStep, placeholdersFor, problemsAt, STEP_KIND_INFO, STEP_KINDS, tidy, type StepKind } from '../../actionsMeta';
  import { api, errorMessage } from '../../api';
  import { actions } from '../../stores/actions.svelte';
  import { services } from '../../stores/services.svelte';
  import { toasts } from '../../stores/toasts.svelte';
  import type { ActionDef, ActionInfo, ActionInput, ActionScope, ScriptInfo } from '../../types';
  import Button from '../Button.svelte';
  import Icon from '../Icon.svelte';
  import MoreMenu, { type MenuItem } from '../MoreMenu.svelte';
  import GuardList from './GuardList.svelte';
  import StepEditor from './StepEditor.svelte';

  interface Props {
    /** The action being edited; null for a new one (then `seed` is its starting point). */
    info: ActionInfo | null;
    seed?: ActionDef | null;
    scripts: ScriptInfo[];
    groups: string[];
    onsaved: (list: ActionInfo[], id: string) => void;
    /** Leave the builder without saving (back to the action, or to nothing for a new one). */
    ondone: () => void;
    onremoved: (list: ActionInfo[]) => void;
    onduplicate: (def: ActionDef) => void;
  }
  let { info, seed = null, scripts, groups, onsaved, ondone, onremoved, onduplicate }: Props = $props();

  const initial = untrack(() => structuredClone($state.snapshot(info?.def ?? seed ?? blankDef())) as ActionDef);
  let draft = $state<ActionDef>(structuredClone(initial));
  let id = $state(untrack(() => info?.id ?? idFromLabel(initial.label)));
  let idTouched = $state(untrack(() => info !== null));
  let tab = $state<'builder' | 'toml'>('builder');
  let tomlText = $state('');
  let tomlError = $state<string | null>(null);
  let problems = $state<string[]>([]);
  let saving = $state(false);
  /** Which steps are unfolded: a new action shows them all, an existing one the first. */
  let openSteps = $state<boolean[]>(untrack(() => initial.steps.map((_, i) => info === null || i === 0)));
  let openInputs = $state<boolean[]>(untrack(() => (initial.inputs ?? []).map(() => info === null)));
  let detailsOpen = $state(untrack(() => info === null));

  const isNew = $derived(info === null);
  const dirty = $derived(isNew || JSON.stringify(tidy($state.snapshot(draft) as ActionDef)) !== JSON.stringify(tidy(initial)) || id !== info?.id);
  const vars = $derived(placeholdersFor(draft));
  const general = $derived(problems.filter((p) => !/^(step|input) \d+: /.test(p)));

  $effect(() => {
    if (!idTouched) id = idFromLabel(draft.label);
  });

  // live validation (the backend's rules)
  $effect(() => {
    const def = tidy($state.snapshot(draft) as ActionDef);
    const t = setTimeout(() => {
      api.validateAction(def).then(
        (p) => (problems = p),
        () => {},
      );
    }, 250);
    return () => clearTimeout(t);
  });

  async function showToml() {
    try {
      tomlText = await api.actionToToml(tidy($state.snapshot(draft) as ActionDef));
      tomlError = null;
      tab = 'toml';
    } catch (e) {
      toasts.push('error', `TOML: ${errorMessage(e)}`);
    }
  }

  async function applyToml(): Promise<boolean> {
    try {
      const [def] = await api.actionFromToml(tomlText);
      draft = def;
      openSteps = def.steps.map((_, i) => openSteps[i] ?? false);
      openInputs = (def.inputs ?? []).map((_, i) => openInputs[i] ?? false);
      tomlError = null;
      return true;
    } catch (e) {
      tomlError = errorMessage(e);
      return false;
    }
  }

  async function backToBuilder() {
    if (tab === 'builder') return;
    if (await applyToml()) tab = 'builder';
  }

  async function save() {
    if (tab === 'toml' && !(await applyToml())) return;
    saving = true;
    try {
      const list = await api.saveAction(id, tidy($state.snapshot(draft) as ActionDef), info?.id ?? null);
      toasts.push('success', `Saved ${draft.label}`);
      actions.version++;
      onsaved(list, id);
    } catch (e) {
      toasts.push('error', `Save: ${errorMessage(e)}`);
    } finally {
      saving = false;
    }
  }

  async function copyToml() {
    try {
      const text = await api.actionToToml(tidy($state.snapshot(draft) as ActionDef));
      await navigator.clipboard.writeText(`# ${id}.toml\n${text}`);
      toasts.push('success', 'Copied the TOML: paste it into Import on another PC, or save it as a file');
    } catch (e) {
      toasts.push('error', `Copy: ${errorMessage(e)}`);
    }
  }

  async function remove() {
    if (!info) return;
    try {
      const list = info.source === 'builtin' ? await api.setActionHidden(info.id, !info.hidden) : await api.deleteAction(info.id);
      toasts.push(
        'success',
        info.source === 'builtin' ? (info.hidden ? `${draft.label} is shown again` : `${draft.label} is hidden`) : info.source === 'override' ? 'Built-in restored' : `Deleted ${draft.label}`,
      );
      actions.version++;
      onremoved(list);
    } catch (e) {
      toasts.push('error', errorMessage(e));
    }
  }

  const menu = $derived<MenuItem[]>([
    { label: 'Copy TOML', icon: 'copy', onclick: copyToml },
    { label: 'Duplicate', icon: 'plus', onclick: () => onduplicate({ ...structuredClone($state.snapshot(draft) as ActionDef), label: `${draft.label} (copy)` }) },
    ...(info
      ? [
          info.source === 'builtin'
            ? { label: info.hidden ? 'Show it again' : 'Hide it', onclick: remove }
            : info.source === 'override'
              ? { label: 'Restore the built-in', icon: 'restart' as const, onclick: remove }
              : { label: 'Delete', icon: 'trash' as const, danger: true, onclick: remove },
        ]
      : []),
  ]);

  /** The back link: leaving with unsaved edits asks first. */
  let confirmLeave = $state(false);
  function leave() {
    const untouched = isNew && !draft.label && draft.steps.every((s) => !(s.run ?? '').trim());
    if (dirty && !untouched) confirmLeave = true;
    else ondone();
  }

  function setScope(s: ActionScope) {
    draft.scope = s;
    if (s !== 'service') draft.service = '';
  }

  // ---- steps ----
  let addOpen = $state(false);
  let addRoot = $state<HTMLDivElement>();
  async function addStep(kind: StepKind) {
    addOpen = false;
    draft.steps = [...draft.steps, newStep(kind, draft.scope, scripts.map((s) => s.name))];
    openSteps = [...openSteps.map(() => false), true];
    await tick();
    document.getElementById(`step-${draft.steps.length}`)?.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  }
  function moveStep(i: number, d: number) {
    const move = <T,>(arr: T[]) => {
      const a = [...arr];
      const [x] = a.splice(i, 1);
      if (x !== undefined) a.splice(i + d, 0, x);
      return a;
    };
    draft.steps = move(draft.steps);
    openSteps = move(openSteps);
  }
  function removeStep(i: number) {
    draft.steps = draft.steps.filter((_, j) => j !== i);
    openSteps = openSteps.filter((_, j) => j !== i);
  }

  /** " in step 3", " in input 1", or ": the text" for the rest. */
  function problemWhere(p: string): string {
    const m = /^(step|input) (\d+): /.exec(p);
    return m ? `${problems.length === 1 ? '' : ', first'} in ${m[1]} ${m[2]}` : `: ${p}`;
  }

  /** The save bar's problem link: unfold the step (or input) and bring it into view. */
  async function showProblem(p: string) {
    const m = /^(step|input) (\d+): /.exec(p);
    if (m?.[1] === 'step') {
      openSteps[Number(m[2]) - 1] = true;
      await tick();
      document.getElementById(`step-${m[2]}`)?.scrollIntoView({ block: 'center', behavior: 'smooth' });
    } else if (m?.[1] === 'input') {
      openInputs[Number(m[2]) - 1] = true;
      await tick();
      document.getElementById(`input-${m[2]}`)?.scrollIntoView({ block: 'center', behavior: 'smooth' });
    } else {
      detailsOpen = true;
    }
  }

  // ---- inputs ----
  function addInput() {
    const n = (draft.inputs?.length ?? 0) + 1;
    draft.inputs = [...(draft.inputs ?? []), { id: `value${n}`, label: `Value ${n}` }];
    openInputs = [...openInputs, true];
  }
  function patchInput(i: number, p: Partial<ActionInput>) {
    draft.inputs = (draft.inputs ?? []).map((x, j) => (j === i ? { ...x, ...p } : x));
  }
  function removeInput(i: number) {
    draft.inputs = (draft.inputs ?? []).filter((_, j) => j !== i);
    openInputs = openInputs.filter((_, j) => j !== i);
  }
  function inputSummary(x: ActionInput): string {
    if (x.choices?.length) return `Pick one: ${x.choices.map((c) => (c === x.default ? `${c} (default)` : c)).join(', ')}`;
    return `Free text${x.default ? `, default ${x.default}` : ''}${x.optional ? ', optional' : ''}`;
  }

  const SOURCE = { builtin: 'built in', user: 'yours', override: 'edited built-in' } as const;
  const field = 'h-control-md rounded-ctl border border-line bg-surface px-2.5 text-sm text-fg placeholder:text-faint';
  const small = 'h-8 rounded-ctl border border-line bg-surface px-2 text-sm text-fg placeholder:text-faint';
  const dashed = 'h-control-sm rounded-full border border-dashed border-faint px-3 text-sm text-fg/80 transition-colors hover:text-fg';
</script>

<svelte:window onclick={(ev) => addOpen && addRoot && !addRoot.contains(ev.target as Node) && (addOpen = false)} />

<div class="flex flex-col gap-5">
  {#if confirmLeave}
    <div class="-mb-2 flex flex-wrap items-center gap-2 text-sm" role="alert">
      <span class="text-fg/80">Leave without saving your changes?</span>
      <Button size="sm" variant="danger" onclick={ondone}>Leave</Button>
      <Button size="sm" variant="ghost" onclick={() => (confirmLeave = false)}>Keep editing</Button>
    </div>
  {:else}
    <button type="button" class="-mb-2 flex items-center gap-1 self-start text-sm text-muted hover:text-fg" onclick={leave}>
      <Icon name="chevron" size={12} class="rotate-180" />{isNew ? 'All actions' : `Back to ${initial.label || 'the action'}`}
    </button>
  {/if}
  <header class="flex flex-wrap items-center gap-3">
    <div class="flex min-w-0 flex-1 flex-col gap-0.5">
      <label for="act-label" class="text-sm text-muted">
        {draft.group || 'No group'} · {isNew ? 'new' : info ? SOURCE[info.source] : ''}{info?.source === 'builtin' ? ', saving makes your own version' : ''}
      </label>
      <input
        id="act-label"
        class="-ml-2 max-w-xl rounded-ctl border border-transparent bg-transparent px-2 py-0.5 text-2xl font-semibold tracking-tight text-fg placeholder:text-faint hover:border-line focus:border-line"
        placeholder="Name the action"
        bind:value={draft.label}
      />
    </div>
    <div class="flex overflow-hidden rounded-ctl border border-line text-sm" role="tablist" aria-label="Edit as">
      <button type="button" role="tab" aria-selected={tab === 'builder'} class="h-8 px-3 {tab === 'builder' ? 'bg-card-hi font-semibold text-fg' : 'text-muted hover:text-fg'}" onclick={backToBuilder}>Builder</button>
      <button type="button" role="tab" aria-selected={tab === 'toml'} class="h-8 px-3 {tab === 'toml' ? 'bg-card-hi font-semibold text-fg' : 'text-muted hover:text-fg'}" onclick={showToml}>TOML</button>
    </div>
    <MoreMenu label="More: copy TOML, duplicate{info ? (info.source === 'user' ? ', delete' : info.source === 'override' ? ', restore' : ', hide') : ''}" items={menu} />
  </header>

  {#if tab === 'toml'}
    <textarea class="mono h-[30rem] w-full rounded-ctl border border-line bg-surface p-3 text-xs text-fg" spellcheck="false" aria-label="Action TOML" bind:value={tomlText}></textarea>
    {#if tomlError}<p class="text-sm text-danger">{tomlError}</p>{/if}
  {:else}
    <div class="flex flex-wrap items-start gap-5">
      <!-- steps: the main thing -->
      <section aria-labelledby="steps-h" class="flex min-w-0 flex-[999_1_34rem] flex-col gap-2.5">
        <div class="flex flex-wrap items-baseline gap-x-3">
          <h3 id="steps-h" class="text-base">Steps</h3>
          <span class="text-sm text-muted">Run in order. The first one that fails stops the run.</span>
        </div>
        <ol class="flex flex-col gap-2">
          {#each draft.steps as _, i (i)}
            <StepEditor
              bind:step={draft.steps[i]!}
              bind:open={openSteps[i]!}
              index={i}
              count={draft.steps.length}
              scope={draft.scope}
              {scripts}
              {vars}
              problems={problemsAt(problems, 'step', i + 1)}
              onmove={(d) => moveStep(i, d)}
              onremove={() => removeStep(i)}
            />
          {/each}
        </ol>
        <div class="relative self-start" bind:this={addRoot}>
          <button type="button" class="flex h-control-md items-center gap-1.5 rounded-ctl border border-dashed border-faint px-3.5 text-fg transition-colors hover:bg-card" aria-expanded={addOpen} onclick={() => (addOpen = !addOpen)}>
            <Icon name="plus" size={15} />Add a step
          </button>
          {#if addOpen}
            <div role="menu" aria-label="Step types" class="absolute left-0 z-20 mt-1 flex w-[26rem] max-w-[80vw] flex-col gap-0.5 rounded-panel border border-line bg-card p-1.5 shadow-lg">
              {#each STEP_KINDS.filter((k) => k.kind !== 'script' || scripts.length) as k (k.kind)}
                {const meta = $derived(STEP_KIND_INFO[k.kind])}
                <button type="button" role="menuitem" class="flex items-start gap-3 rounded-ctl px-2.5 py-2 text-left hover:bg-card-hi" onclick={() => addStep(k.kind)}>
                  <span class="mono flex size-8 shrink-0 items-center justify-center rounded-ctl bg-card-hi text-xs text-accent">{meta.glyph}</span>
                  <span class="flex flex-col">
                    <span class="font-semibold">{meta.label}</span>
                    <span class="text-sm text-muted">{meta.blurb}</span>
                  </span>
                </button>
              {/each}
            </div>
          {/if}
        </div>
      </section>

      <!-- everything that isn't a step -->
      <aside aria-label="Details" class="flex min-w-[17rem] flex-[1_1_18rem] flex-col gap-4 rounded-panel border border-line bg-sidebar p-4 text-sm lg:max-w-[21rem]">
        <div class="flex flex-col gap-1.5">
          <span class="text-fg/80">Runs on</span>
          <div class="grid grid-cols-3 overflow-hidden rounded-ctl border border-line" role="radiogroup" aria-label="Runs on">
            {#each [['site', 'A site'], ['service', 'A service'], ['global', 'Pilotlight']] as [s, l] (s)}
              <button
                type="button"
                role="radio"
                aria-checked={draft.scope === s}
                class="h-8 border-line not-first:border-l {draft.scope === s ? 'bg-accent-dim font-semibold text-accent' : 'text-fg/80 hover:text-fg'}"
                onclick={() => setScope(s as ActionScope)}>{l}</button
              >
            {/each}
          </div>
          {#if draft.scope === 'service'}
            <select class="{small} mt-1" aria-label="Which service" bind:value={draft.service}>
              <option value="">Every service</option>
              {#each services.list as s (s.name)}<option value={s.name}>{s.label}</option>{/each}
            </select>
          {/if}
        </div>

        <div class="flex flex-col gap-1.5">
          <span class="text-fg/80">Offer it only when</span>
          <GuardList values={draft.when} onchange={(v) => (draft.when = v)} empty={draft.scope === 'site' ? 'Offered on every site' : 'Always offered'} />
        </div>

        <div class="flex flex-col gap-1.5">
          <span class="text-fg/80">Asks for</span>
          {#each draft.inputs ?? [] as input, i (i)}
            {const ip = $derived(problemsAt(problems, 'input', i + 1))}
            <div id="input-{i + 1}" class="flex flex-col gap-1.5 rounded-ctl border bg-card px-2.5 py-2 {ip.length ? 'border-danger/60' : 'border-line'}">
              <div class="flex items-baseline gap-2">
                <span class="min-w-0 truncate font-semibold">{input.label || input.id}</span>
                <span class="mono min-w-0 truncate text-xs text-muted">{`{input.${input.id}}`}</span>
                <button type="button" class="ml-auto text-accent hover:underline" aria-expanded={!!openInputs[i]} onclick={() => (openInputs[i] = !openInputs[i])}>{openInputs[i] ? 'Done' : 'Edit'}</button>
              </div>
              {#if openInputs[i]}
                <div class="grid grid-cols-[4.5rem_1fr] items-center gap-x-2 gap-y-1.5">
                  <label class="text-muted" for="input-{i}-label">Label</label>
                  <input id="input-{i}-label" class={small} value={input.label} oninput={(e) => patchInput(i, { label: e.currentTarget.value })} />
                  <label class="text-muted" for="input-{i}-id">Name</label>
                  <input id="input-{i}-id" class="mono {small}" spellcheck="false" value={input.id} oninput={(e) => patchInput(i, { id: e.currentTarget.value })} />
                  <label class="text-muted" for="input-{i}-choices">Choices</label>
                  <input
                    id="input-{i}-choices"
                    class="mono {small}"
                    placeholder="blank = free text"
                    value={(input.choices ?? []).join(', ')}
                    onchange={(e) => patchInput(i, { choices: e.currentTarget.value.split(',').map((x) => x.trim()).filter(Boolean) })}
                  />
                  <label class="text-muted" for="input-{i}-default">Default</label>
                  <input id="input-{i}-default" class="mono {small}" value={input.default ?? ''} oninput={(e) => patchInput(i, { default: e.currentTarget.value })} />
                </div>
                <div class="flex items-center gap-3">
                  <label class="flex items-center gap-1.5 text-muted"><input type="checkbox" class="accent-accent" checked={!!input.optional} onchange={(e) => patchInput(i, { optional: e.currentTarget.checked })} /> Optional</label>
                  <button type="button" class="ml-auto flex items-center gap-1 text-muted hover:text-danger" onclick={() => removeInput(i)}><Icon name="trash" size={13} />Remove</button>
                </div>
              {:else}
                <span class="text-muted">{inputSummary(input)}</span>
              {/if}
              {#each ip as p (p)}<span class="flex items-start gap-1.5 text-danger"><Icon name="alert" size={13} class="mt-0.5 shrink-0" />{p}</span>{/each}
            </div>
          {:else}
            <span class="text-muted">Nothing; it runs straight away.</span>
          {/each}
          <button type="button" class="{dashed} self-start" onclick={addInput}>+ Input</button>
        </div>

        <div class="flex flex-col gap-1.5">
          <label for="act-confirm" class="text-fg/80">Ask before running</label>
          <textarea
            id="act-confirm"
            rows="2"
            class="resize-y rounded-ctl border border-line bg-surface px-2.5 py-2 text-sm text-fg placeholder:text-faint"
            placeholder={"e.g. This wipes {site.domain}'s database. Continue?"}
            bind:value={draft.confirm}
          ></textarea>
          <span class="text-xs text-muted">Leave it empty to run without asking.</span>
        </div>

        <label class="flex items-center gap-2">
          <input type="checkbox" class="size-4 accent-accent" bind:checked={draft.pinned} />
          Pin it to the top of Tools
        </label>

        <details class="border-t border-line pt-3" bind:open={detailsOpen}>
          <summary class="cursor-pointer text-fg/80 hover:text-fg">Group, description and file name</summary>
          <div class="mt-3 flex flex-col gap-3">
            <div class="flex flex-col gap-1">
              <label class="text-muted" for="act-group">Group</label>
              <input id="act-group" class={small} list="act-groups" placeholder="Laravel, Database..." bind:value={draft.group} />
              <datalist id="act-groups">{#each groups as g (g)}<option value={g}></option>{/each}</datalist>
            </div>
            <div class="flex flex-col gap-1">
              <label class="text-muted" for="act-desc">Description</label>
              <textarea id="act-desc" rows="2" class="resize-y rounded-ctl border border-line bg-surface px-2 py-1.5 text-sm text-fg placeholder:text-faint" placeholder="Shown on its page and as a tooltip" bind:value={draft.description}></textarea>
            </div>
            <div class="flex flex-col gap-1">
              <label class="text-muted" for="act-id">File name</label>
              <span class="flex items-center gap-1">
                <input
                  id="act-id"
                  class="mono {small} min-w-0 flex-1 disabled:opacity-60"
                  spellcheck="false"
                  bind:value={id}
                  oninput={() => (idTouched = true)}
                  disabled={info?.source === 'builtin' || info?.source === 'override'}
                />
                <span class="mono text-muted">.toml</span>
              </span>
              {#if info?.source === 'builtin' || info?.source === 'override'}<span class="text-xs text-muted">A built-in's file name stays the same.</span>{/if}
            </div>
          </div>
        </details>
      </aside>
    </div>
  {/if}

  {#if general.length}
    <ul class="flex flex-col gap-1 rounded-ctl border border-danger/40 bg-danger-dim px-3 py-2 text-sm text-danger">
      {#each general as p (p)}<li>{p}</li>{/each}
    </ul>
  {/if}

  <!-- the save bar stays in view while you scroll -->
  <div class="sticky bottom-0 z-10 -mx-5 -mb-4 flex flex-wrap items-center gap-3 rounded-b-panel border-t border-line bg-sidebar px-5 py-3">
    {#if dirty}
      <span class="flex items-center gap-2 text-fg/80"><span aria-hidden="true" class="size-2 rounded-full bg-accent"></span>{isNew ? 'Not saved yet' : 'Unsaved changes'}</span>
    {:else}
      <span class="text-muted">No changes</span>
    {/if}
    {#if problems.length}
      <button type="button" class="flex min-w-0 items-center gap-1.5 text-sm text-danger hover:underline" onclick={() => showProblem(problems[0]!)}>
        <Icon name="alert" size={14} class="shrink-0" />
        <span class="truncate">{problems.length === 1 ? '1 problem' : `${problems.length} problems`}{problemWhere(problems[0]!)}</span>
      </button>
    {/if}
    <span class="flex-1"></span>
    {#if dirty}
      <Button variant="ghost" onclick={ondone}>{isNew ? 'Cancel' : 'Discard'}</Button>
      <Button variant="primary" icon="check" disabled={saving || problems.length > 0 || !id} onclick={save}>
        {info?.source === 'builtin' ? 'Save my version' : 'Save'}
      </Button>
    {:else}
      <Button onclick={ondone}>Done</Button>
    {/if}
  </div>
</div>
