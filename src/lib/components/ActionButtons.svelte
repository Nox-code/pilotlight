<script lang="ts">
  import { api } from '../api';
  import { actions } from '../stores/actions.svelte';
  import { nav } from '../stores/nav.svelte';
  import { services } from '../stores/services.svelte';
  import type { ActionOffer, ActionTarget } from '../types';
  import Button from './Button.svelte';
  import Icon from './Icon.svelte';

  interface Props {
    target: ActionTarget;
    /** Shown in the run dialog title ("ally.test"). */
    where: string;
    /** A row of small buttons, only what can run now, no headings (service cards). */
    inline?: boolean;
    /** Show actions that cannot run here (disabled, with the reason). */
    showUnavailable?: boolean;
  }
  let { target, where, inline = false, showUnavailable = true }: Props = $props();

  let offers = $state<ActionOffer[]>([]);
  let loaded = $state(false);

  $effect(() => {
    void actions.version;
    // guards such as running:mysql change with the service state
    void (target.service ? services.statusOf(target.service)?.state : null);
    const t = { site: target.site ?? null, service: target.service ?? null };
    api.actionOffers(t).then(
      (o) => {
        offers = o;
        loaded = true;
      },
      () => {
        loaded = true;
      },
    );
  });

  const visible = $derived(
    offers
      .filter((o) => (showUnavailable && !inline) || o.available)
      .sort((a, b) => Number(b.pinned) - Number(a.pinned)),
  );
  const groups = $derived.by(() => {
    const m = new Map<string, ActionOffer[]>();
    for (const o of visible) {
      const g = o.group || 'Actions';
      m.set(g, [...(m.get(g) ?? []), o]);
    }
    return [...m.entries()];
  });
</script>

{#if inline}
  {#each visible as o (o.id)}
    <button
      type="button"
      class="inline-flex items-center gap-1 text-muted hover:text-fg"
      title={o.description || o.steps.join(' → ')}
      onclick={() => actions.request(o, target, where)}
    >
      <Icon name="bolt" size={14} />
      {o.label}
    </button>
  {/each}
{:else if loaded}
  <div class="flex flex-col gap-2">
    {#each groups as [group, list] (group)}
      <div class="flex flex-wrap items-center gap-1.5">
        <span class="w-20 shrink-0 text-sm text-muted">{group}</span>
        {#each list as o (o.id)}
          <Button
            size="sm"
            variant={o.pinned ? 'secondary' : 'ghost'}
            disabled={!o.available}
            title={o.available ? o.description || o.steps.join(' → ') : `Not here: ${o.reason}`}
            onclick={() => actions.request(o, target, where)}
          >
            {o.label}{o.inputs.length || o.confirm ? '...' : ''}
          </Button>
        {/each}
      </div>
    {:else}
      <p class="text-sm text-muted">No actions apply here.</p>
    {/each}
    <button type="button" class="self-start text-xs text-accent hover:underline" onclick={() => nav.go('actions')}>
      Add or edit actions
    </button>
  </div>
{/if}
