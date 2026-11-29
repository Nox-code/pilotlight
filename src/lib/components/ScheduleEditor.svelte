<script lang="ts">
  import { api } from '../api';
  import { DAY_NAMES, formatWhen, fromForm, secondsText, toForm, type WhenForm } from '../scheduleForm';
  import { schedules } from '../stores/schedules.svelte';
  import { services } from '../stores/services.svelte';
  import { sites } from '../stores/sites.svelte';
  import type { ActionDef, ActionInfo, ScheduleDef, WhenPreview } from '../types';
  import Button from './Button.svelte';
  import Dialog from './Dialog.svelte';

  /** Edits `schedules.editing` (a new one when its id is empty). */
  let def = $state<ScheduleDef | null>(null);
  let form = $state<WhenForm>(toForm({ kind: 'cron', expr: '* * * * *' }));
  let customTimeout = $state(false);
  let timeout = $state(300);
  let saving = $state(false);
  let actionList = $state<(ActionInfo & { def: ActionDef })[]>([]);

  $effect(() => {
    const e = schedules.editing;
    if (!e) return;
    def = structuredClone($state.snapshot(e) as ScheduleDef);
    form = toForm(e.when);
    customTimeout = e.timeoutSecs != null;
    timeout = e.timeoutSecs ?? 300;
    if (!sites.state) void sites.refresh();
    api.listActions().then(
      (list) => (actionList = list.filter((a): a is ActionInfo & { def: ActionDef } => !!a.def && !a.hidden && !a.problems.length)),
      () => (actionList = []),
    );
  });

  const when = $derived(fromForm(form));
  let preview = $state<WhenPreview | null>(null);
  $effect(() => {
    const w = when;
    if (!w) {
      preview = null;
      return;
    }
    let stale = false;
    const t = setTimeout(() => {
      api.previewScheduleWhen(w).then((p) => {
        if (!stale) preview = p;
      });
    }, 200);
    return () => {
      stale = true;
      clearTimeout(t);
    };
  });

  const siteList = $derived(sites.state?.sites ?? []);
  const chosenAction = $derived(def?.run.kind === 'action' ? actionList.find((a) => a.id === (def!.run as { action: string }).action) : undefined);
  const scope = $derived(def?.run.kind === 'action' ? (chosenAction?.def.scope ?? 'global') : def?.run.kind === 'dbBackups' ? 'none' : 'command');

  function setKind(kind: 'command' | 'action') {
    if (!def || def.run.kind === kind) return;
    def.run = kind === 'command' ? { kind: 'command', command: '' } : { kind: 'action', action: actionList[0]?.id ?? '', inputs: {} };
    fitTarget();
  }
  /** Keeps site/service in line with what the action can run on. */
  function fitTarget() {
    if (!def) return;
    if (def.run.kind === 'command') {
      def.service = null;
      return;
    }
    const a = actionList.find((x) => x.id === (def!.run as { action: string }).action);
    const sc = a?.def.scope ?? 'global';
    if (sc !== 'site') def.site = null;
    else if (!def.site) def.site = siteList[0]?.name ?? null;
    if (sc !== 'service') def.service = null;
    else def.service = a?.def.service || def.service || services.list[0]?.name || null;
  }

  function inputValue(id: string): string {
    return def?.run.kind === 'action' ? (def.run.inputs?.[id] ?? '') : '';
  }
  function setInput(id: string, v: string) {
    if (def?.run.kind !== 'action') return;
    def.run.inputs = { ...(def.run.inputs ?? {}), [id]: v };
  }

  function toggleDay(d: number) {
    form.days = form.days.includes(d) ? form.days.filter((x) => x !== d) : [...form.days, d];
  }

  const canSave = $derived(
    !!def && !!when && !preview?.error && (def.run.kind === 'command' ? def.run.command.trim() !== '' : def.run.kind === 'action' ? !!def.run.action : true) && (!customTimeout || (timeout >= 1 && timeout <= 3600)),
  );

  async function save() {
    if (!def || !when || !canSave) return;
    saving = true;
    const out: ScheduleDef = { ...$state.snapshot(def), when, timeoutSecs: customTimeout ? timeout : null };
    const ok = await schedules.save(out);
    saving = false;
    if (ok) schedules.editing = null;
  }

  const field = 'h-9 rounded-ctl border border-line bg-surface px-2.5 text-fg';
  const label = 'text-xs font-semibold tracking-wide text-muted uppercase';
</script>

<Dialog open={schedules.editing !== null} title={def?.id ? `Edit ${def.label}` : 'New schedule'} onclose={() => (schedules.editing = null)} width="38rem">
  {#if def}
    <form
      class="flex flex-col gap-5"
      onsubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      <div class="flex flex-col gap-1.5">
        <label class={label} for="sched-label">Name</label>
        <input id="sched-label" class={field} placeholder="Taken from what it runs when left empty" bind:value={def.label} />
      </div>

      <fieldset class="flex flex-col gap-2">
        <legend class="{label} mb-1.5">What</legend>
        {#if def.run.kind === 'dbBackups'}
          <p class="text-sm">Dump each user database into Pilotlight's backups folder. A dump is kept only when the database changed, and the oldest automatic ones are removed past the number set on the Databases page.</p>
        {:else}
          <div class="flex gap-4">
            <label class="flex items-center gap-1.5"><input type="radio" class="accent-accent" checked={def.run.kind === 'command'} onchange={() => setKind('command')} /> A command</label>
            <label class="flex items-center gap-1.5"><input type="radio" class="accent-accent" checked={def.run.kind === 'action'} onchange={() => setKind('action')} disabled={!actionList.length} /> An action</label>
          </div>
        {/if}
        {#if def.run.kind === 'command'}
          <label class="sr-only" for="sched-cmd">Command</label>
          <input id="sched-cmd" class="{field} mono" placeholder="php artisan schedule:run" spellcheck="false" bind:value={def.run.command} />
          <p class="text-xs text-muted">Runs with <code>cmd /c</code> {def.site ? 'in the site folder, with its PHP' : 'in the stack folder'} and the stack's tools first on PATH, like a site process.</p>
        {:else if def.run.kind === 'action'}
          <label class="sr-only" for="sched-action">Action</label>
          <select id="sched-action" class={field} bind:value={def.run.action} onchange={fitTarget}>
            {#each actionList as a (a.id)}<option value={a.id}>{a.def.group ? `${a.def.group}: ` : ''}{a.def.label}</option>{/each}
          </select>
          {#if chosenAction?.def.description}<p class="text-xs text-muted">{chosenAction.def.description}</p>{/if}
          {#each chosenAction?.def.inputs ?? [] as inp (inp.id)}
            <div class="flex items-center gap-2">
              <label class="w-36 shrink-0 text-sm text-muted" for="sched-in-{inp.id}">{inp.label}</label>
              {#if inp.choices?.length}
                <select id="sched-in-{inp.id}" class="{field} flex-1" value={inputValue(inp.id) || inp.default || ''} onchange={(e) => setInput(inp.id, e.currentTarget.value)}>
                  {#each inp.choices as c (c)}<option value={c}>{c}</option>{/each}
                </select>
              {:else}
                <input id="sched-in-{inp.id}" class="{field} flex-1" placeholder={inp.placeholder ?? inp.default ?? ''} value={inputValue(inp.id)} oninput={(e) => setInput(inp.id, e.currentTarget.value)} />
              {/if}
            </div>
          {/each}
        {/if}
      </fieldset>

      {#if scope === 'command' || scope === 'site'}
        <div class="flex flex-col gap-1.5">
          <label class={label} for="sched-site">Where</label>
          <select id="sched-site" class={field} value={def.site ?? ''} onchange={(e) => (def!.site = e.currentTarget.value || null)}>
            {#if scope === 'command'}<option value="">The stack folder (no site)</option>{/if}
            {#each siteList as s (s.name)}<option value={s.name}>{s.domain}</option>{/each}
          </select>
        </div>
      {:else if scope === 'service' && !chosenAction?.def.service}
        <div class="flex flex-col gap-1.5">
          <label class={label} for="sched-svc">Service</label>
          <select id="sched-svc" class={field} bind:value={def.service}>
            {#each services.list as s (s.name)}<option value={s.name}>{s.label}</option>{/each}
          </select>
        </div>
      {/if}

      <fieldset class="flex flex-col gap-2">
        <legend class="{label} mb-1.5">When</legend>
        <div class="flex flex-wrap items-center gap-2">
          <label class="sr-only" for="sched-mode">Kind</label>
          <select id="sched-mode" class={field} bind:value={form.mode}>
            <option value="every">Every…</option>
            <option value="daily">Daily</option>
            <option value="weekly">Weekly</option>
            <option value="cron">Cron expression</option>
          </select>
          {#if form.mode === 'every'}
            <label class="sr-only" for="sched-n">How many</label>
            <input id="sched-n" type="number" min="1" class="{field} w-24" bind:value={form.n} />
            <label class="sr-only" for="sched-unit">Unit</label>
            <select id="sched-unit" class={field} bind:value={form.unit}>
              <option value="seconds">seconds</option>
              <option value="minutes">minutes</option>
              <option value="hours">hours</option>
            </select>
          {:else if form.mode === 'daily' || form.mode === 'weekly'}
            <label class="text-muted" for="sched-time">at</label>
            <input id="sched-time" type="time" class="{field} w-32" bind:value={form.time} />
          {:else}
            <label class="sr-only" for="sched-expr">Cron expression</label>
            <input id="sched-expr" class="{field} mono flex-1" placeholder="*/5 * * * *" spellcheck="false" bind:value={form.expr} />
          {/if}
        </div>
        {#if form.mode === 'weekly'}
          <div class="flex flex-wrap gap-1.5" role="group" aria-label="Days">
            {#each [1, 2, 3, 4, 5, 6, 0] as d (d)}
              <button
                type="button"
                class="h-8 w-11 rounded-ctl border text-sm {form.days.includes(d) ? 'border-accent bg-accent-dim text-accent' : 'border-line text-muted hover:text-fg'}"
                aria-pressed={form.days.includes(d)}
                onclick={() => toggleDay(d)}>{DAY_NAMES[d]}</button
              >
            {/each}
          </div>
        {/if}
        {#if form.mode === 'cron'}
          <p class="text-xs text-muted">Minute, hour, day of month, month, weekday, as in cron: <code>*/15 * * * *</code>, <code>0 8,17 * * mon-fri</code>, <code>@daily</code>.</p>
        {/if}
        <p class="text-sm {preview?.error ? 'text-danger' : 'text-muted'}" role="status">
          {#if !when}
            {form.mode === 'weekly' ? 'Pick at least one day.' : 'Fill this in to see when it runs.'}
          {:else if preview?.error}
            {preview.error}
          {:else if preview}
            <span class="text-fg">{preview.description}.</span> Next runs: {preview.nextRuns.map((t) => formatWhen(t)).join(', ')}
          {/if}
        </p>
      </fieldset>

      <fieldset class="flex flex-col gap-2">
        <legend class="{label} mb-1.5">Rules</legend>
        <p class="text-sm text-muted">If a run is still going when the next one is due, that one is skipped.</p>
        <div class="flex flex-wrap items-center gap-2">
          <label class="flex items-center gap-1.5">
            <input type="checkbox" class="accent-accent" bind:checked={customTimeout} />
            Stop a run after
          </label>
          {#if customTimeout}
            <input type="number" min="1" max="3600" class="{field} w-24" aria-label="Timeout in seconds" bind:value={timeout} />
            <span class="text-muted">seconds (at most 3600)</span>
          {:else}
            <span class="text-muted">{secondsText(preview?.defaultTimeoutSecs ?? 60)} (the interval, from 1 minute to 1 hour)</span>
          {/if}
        </div>
        <label class="flex items-center gap-1.5">
          <input type="checkbox" class="accent-accent" bind:checked={def.catchUp} />
          Run once when a run was missed (PC asleep or Pilotlight closed)
        </label>
        <p class="-mt-1 pl-5 text-xs text-muted">Useful for daily jobs such as backups. Missed runs are never replayed one by one.</p>
      </fieldset>
      <button type="submit" class="hidden" aria-hidden="true" tabindex="-1"></button>
    </form>
  {/if}
  {#snippet footer()}
    <Button variant="ghost" onclick={() => (schedules.editing = null)}>Cancel</Button>
    <Button variant="primary" icon="check" disabled={!canSave || saving} onclick={save}>{def?.id ? 'Save' : 'Schedule it'}</Button>
  {/snippet}
</Dialog>
