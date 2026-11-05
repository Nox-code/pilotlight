<script lang="ts">
  import { untrack } from 'svelte';
  import { blankDef, idFromLabel, placeholdersFor, tidy } from '../../actionsMeta';
  import { api, errorMessage } from '../../api';
  import { actions } from '../../stores/actions.svelte';
  import { services } from '../../stores/services.svelte';
  import { sites } from '../../stores/sites.svelte';
  import { toasts } from '../../stores/toasts.svelte';
  import type { ActionDef, ActionInfo, ActionInput, ActionScope, ActionStep, ScriptInfo } from '../../types';
  import Button from '../Button.svelte';
  import Icon from '../Icon.svelte';
  import GuardList from './GuardList.svelte';
  import StepEditor from './StepEditor.svelte';

  interface Props {
    /** The action being edited; null for a new one (then `seed` is its starting point). */
    info: ActionInfo | null;
    seed?: ActionDef | null;
    scripts: ScriptInfo[];
    groups: string[];
    onsaved: (list: ActionInfo[], id: string) => void;
    onremoved: (list: ActionInfo[]) => void;
    onduplicate: (def: ActionDef) => void;
  }
  let { info, seed = null, scripts, groups, onsaved, onremoved, onduplicate }: Props = $props();

  const initial = untrack(() => structuredClone($state.snapshot(info?.def ?? seed ?? blankDef())) as ActionDef);
  let draft = $state<ActionDef>(structuredClone(initial));
  let id = $state(untrack(() => info?.id ?? idFromLabel(initial.label)));
  let idTouched = $state(untrack(() => info !== null));
  let tab = $state<'builder' | 'toml'>('builder');
  let tomlText = $state('');
  let tomlError = $state<string | null>(null);
  let problems = $state<string[]>([]);
  let saving = $state(false);

  const isNew = $derived(info === null);
  const dirty = $derived(isNew || JSON.stringify(tidy($state.snapshot(draft) as ActionDef)) !== JSON.stringify(tidy(initial)) || id !== info?.id);
  const vars = $derived(placeholdersFor(draft));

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
      tomlError = null;
      return true;
    } catch (e) {
      tomlError = errorMessage(e);
      return false;
    }
  }

  async function backToBuilder() {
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

  // try it on a site / service
  const siteList = $derived(sites.state?.sites ?? []);
  let trySite = $state('');
  let tryService = $state('');
  $effect(() => {
    if (!sites.state) void sites.refresh();
  });
  $effect(() => {
    if (!trySite && siteList[0]) trySite = siteList[0].name;
    if (!tryService) tryService = draft.service || services.list[0]?.name || '';
  });

  async function tryIt() {
    if (!info) return;
    const target = draft.scope === 'site' ? { site: trySite } : draft.scope === 'service' ? { service: draft.service || tryService } : {};
    const where = draft.scope === 'site' ? (siteList.find((s) => s.name === trySite)?.domain ?? trySite) : draft.scope === 'service' ? (services.list.find((s) => s.name === target.service)?.label ?? '') : '';
    try {
      const offer = (await api.actionOffers(target)).find((o) => o.id === info.id);
      if (!offer) toasts.push('info', 'It is not offered there (hidden, or it has problems)');
      else actions.request(offer, target, where);
    } catch (e) {
      toasts.push('error', errorMessage(e));
    }
  }

  function setScope(s: ActionScope) {
    draft.scope = s;
    if (s !== 'service') draft.service = '';
  }

  function addStep(step: ActionStep) {
    draft.steps = [...draft.steps, step];
  }
  function moveStep(i: number, d: number) {
    const s = [...draft.steps];
    const [x] = s.splice(i, 1);
    if (x) s.splice(i + d, 0, x);
    draft.steps = s;
  }

  function addInput() {
    const n = (draft.inputs?.length ?? 0) + 1;
    draft.inputs = [...(draft.inputs ?? []), { id: `value${n}`, label: `Value ${n}` }];
  }
  function patchInput(i: number, p: Partial<ActionInput>) {
    draft.inputs = (draft.inputs ?? []).map((x, j) => (j === i ? { ...x, ...p } : x));
  }

  const SOURCE = { builtin: 'Built in', user: 'Yours', override: 'Edited built-in' } as const;
  const field = 'h-8 rounded-ctl border border-line bg-surface px-2 text-sm placeholder:text-faint';
</script>

<div class="flex flex-col gap-4">
  <div class="flex flex-wrap items-center gap-2">
    <h2 class="min-w-0 flex-1 truncate text-lg">{draft.label || 'New action'}</h2>
    {#if info}
      <span class="rounded-full bg-card-hi px-2 py-0.5 text-xs text-muted">{SOURCE[info.source]}</span>
    {/if}
    <div class="flex rounded-ctl border border-line text-sm">
      <button type="button" class="px-2.5 py-1 {tab === 'builder' ? 'bg-card-hi text-fg' : 'text-muted'}" onclick={backToBuilder}>Builder</button>
      <button type="button" class="px-2.5 py-1 {tab === 'toml' ? 'bg-card-hi text-fg' : 'text-muted'}" onclick={showToml}>TOML</button>
    </div>
  </div>

  {#if tab === 'toml'}
    <textarea
      class="mono h-[28rem] w-full rounded-ctl border border-line bg-surface p-3 text-xs text-fg"
      spellcheck="false"
      aria-label="Action TOML"
      bind:value={tomlText}
    ></textarea>
    {#if tomlError}<p class="text-sm text-danger">{tomlError}</p>{/if}
  {:else}
    <section class="grid grid-cols-[7rem_1fr] items-center gap-x-3 gap-y-2.5 text-sm" aria-label="Basics">
      <label class="text-muted" for="act-label">Label</label>
      <input id="act-label" class={field} placeholder="Fresh database and seed" bind:value={draft.label} />

      <label class="text-muted" for="act-id">File name</label>
      <span class="flex items-center gap-1">
        <input id="act-id" class="mono {field} w-64" spellcheck="false" bind:value={id} oninput={() => (idTouched = true)} disabled={info?.source === 'builtin' || info?.source === 'override'} />
        <span class="mono text-faint">.toml</span>
      </span>

      <label class="text-muted" for="act-desc">Description</label>
      <input id="act-desc" class={field} placeholder="optional, shown as a tooltip" bind:value={draft.description} />

      <label class="text-muted" for="act-group">Group</label>
      <span>
        <input id="act-group" class="{field} w-56" list="act-groups" placeholder="Laravel, Database..." bind:value={draft.group} />
        <datalist id="act-groups">{#each groups as g (g)}<option value={g}></option>{/each}</datalist>
      </span>

      <span class="text-muted">Runs on</span>
      <div class="flex flex-wrap items-center gap-3">
        <div class="flex rounded-ctl border border-line" role="radiogroup" aria-label="Scope">
          {#each [['global', 'Kiln (global)'], ['site', 'A site'], ['service', 'A service']] as [s, l] (s)}
            <button
              type="button"
              role="radio"
              aria-checked={draft.scope === s}
              class="px-2.5 py-1 text-sm first:rounded-l-ctl last:rounded-r-ctl {draft.scope === s ? 'bg-accent-dim text-accent' : 'text-muted hover:text-fg'}"
              onclick={() => setScope(s as ActionScope)}>{l}</button
            >
          {/each}
        </div>
        {#if draft.scope === 'service'}
          <select class="{field} w-44" aria-label="Which service" bind:value={draft.service}>
            <option value="">every service</option>
            {#each services.list as s (s.name)}<option value={s.name}>{s.label}</option>{/each}
          </select>
        {/if}
        <label class="flex items-center gap-1.5 text-muted">
          <input type="checkbox" class="accent-accent" bind:checked={draft.pinned} /> Show first
        </label>
      </div>

      <span class="text-muted">Offer only if</span>
      <GuardList values={draft.when} onchange={(v) => (draft.when = v)} empty={draft.scope === 'site' ? 'every site' : 'always'} />

      <label class="text-muted" for="act-confirm">Ask first</label>
      <input id="act-confirm" class={field} placeholder="optional: e.g. This wipes {'{site.domain}'}'s database. Continue?" bind:value={draft.confirm} />
    </section>

    <section class="flex flex-col gap-2" aria-label="Inputs">
      <div class="flex items-center gap-2">
        <h3 class="text-sm font-medium">Inputs</h3>
        <span class="text-xs text-faint">asked when it runs; use them as <span class="mono">{'{input.id}'}</span></span>
        <button type="button" class="ml-auto text-xs text-accent hover:underline" onclick={addInput}>+ input</button>
      </div>
      {#each draft.inputs ?? [] as input, i (i)}
        <div class="flex flex-wrap items-center gap-2 rounded-ctl border border-line bg-card px-2 py-1.5 text-sm">
          <input class="mono {field} w-28" aria-label="Input id" value={input.id} oninput={(e) => patchInput(i, { id: e.currentTarget.value })} />
          <input class="{field} w-40" aria-label="Input label" placeholder="Label" value={input.label} oninput={(e) => patchInput(i, { label: e.currentTarget.value })} />
          <input
            class="mono {field} min-w-40 flex-1"
            aria-label="Choices"
            placeholder="choices, comma separated (blank = free text)"
            value={(input.choices ?? []).join(', ')}
            onchange={(e) => patchInput(i, { choices: e.currentTarget.value.split(',').map((x) => x.trim()).filter(Boolean) })}
          />
          <input class="mono {field} w-28" aria-label="Default" placeholder="default" value={input.default ?? ''} oninput={(e) => patchInput(i, { default: e.currentTarget.value })} />
          <label class="flex items-center gap-1 text-xs text-muted"><input type="checkbox" class="accent-accent" checked={!!input.optional} onchange={(e) => patchInput(i, { optional: e.currentTarget.checked })} /> optional</label>
          <button type="button" class="p-1 text-faint hover:text-danger" aria-label="Remove input" onclick={() => (draft.inputs = (draft.inputs ?? []).filter((_, j) => j !== i))}><Icon name="trash" size={14} /></button>
        </div>
      {/each}
    </section>

    <section class="flex flex-col gap-2" aria-label="Steps">
      <div class="flex items-center gap-2">
        <h3 class="text-sm font-medium">Steps</h3>
        <span class="text-xs text-faint">run in order; Kiln checks each one and stops at the first failure</span>
      </div>
      <ol class="flex flex-col gap-2">
        {#each draft.steps as _, i (i)}
          <StepEditor
            bind:step={draft.steps[i]!}
            index={i}
            count={draft.steps.length}
            scope={draft.scope}
            {scripts}
            {vars}
            onmove={(d) => moveStep(i, d)}
            onremove={() => (draft.steps = draft.steps.filter((_, j) => j !== i))}
          />
        {/each}
      </ol>
      <div class="flex flex-wrap items-center gap-1.5">
        <span class="text-xs text-faint">Add</span>
        <Button size="sm" variant="ghost" icon="plus" onclick={() => addStep({ run: ' ' })}>Command</Button>
        <Button size="sm" variant="ghost" icon="plus" onclick={() => addStep({ label: 'Start MySQL', service: 'start mysql', only_if: ['!running:mysql'] })}>Start a service</Button>
        <Button size="sm" variant="ghost" icon="plus" onclick={() => addStep({ expect: { url: draft.scope === 'site' ? '{site.url}' : 'http://localhost', wait: 15 } })}>Wait for a URL</Button>
        {#if scripts.length}
          <Button size="sm" variant="ghost" icon="plus" onclick={() => addStep({ script: scripts[0]!.name })}>Script</Button>
        {/if}
      </div>
    </section>
  {/if}

  {#if problems.length}
    <ul class="flex flex-col gap-1 rounded-ctl border border-danger/40 bg-danger-dim px-3 py-2 text-sm text-danger">
      {#each problems as p (p)}<li>{p}</li>{/each}
    </ul>
  {/if}

  <div class="flex flex-wrap items-center gap-2 border-t border-line pt-3">
    <Button variant="primary" icon="check" disabled={saving || !dirty || problems.length > 0 || !id} onclick={save}>
      {info?.source === 'builtin' ? 'Save my version' : 'Save'}
    </Button>
    {#if info && !dirty}
      {#if draft.scope === 'site'}
        <select class="{field} w-48" aria-label="Site to try on" bind:value={trySite}>
          {#each siteList as s (s.name)}<option value={s.name}>{s.domain}</option>{/each}
        </select>
      {:else if draft.scope === 'service' && !draft.service}
        <select class="{field} w-40" aria-label="Service to try on" bind:value={tryService}>
          {#each services.list as s (s.name)}<option value={s.name}>{s.label}</option>{/each}
        </select>
      {/if}
      <Button icon="play" disabled={draft.scope === 'site' && !trySite} onclick={tryIt}>Run</Button>
    {/if}
    <span class="flex-1"></span>
    <Button variant="ghost" icon="copy" onclick={copyToml}>Copy TOML</Button>
    <Button variant="ghost" icon="plus" onclick={() => onduplicate({ ...structuredClone($state.snapshot(draft) as ActionDef), label: `${draft.label} (copy)` })}>Duplicate</Button>
    {#if info}
      <Button variant="ghost" icon={info.source === 'user' ? 'trash' : undefined} onclick={remove}>
        {info.source === 'builtin' ? (info.hidden ? 'Show' : 'Hide') : info.source === 'override' ? 'Restore built-in' : 'Delete'}
      </Button>
    {/if}
  </div>
</div>
