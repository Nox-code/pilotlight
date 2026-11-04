<script lang="ts">
  import type { ServiceState } from '../types';

  interface Props {
    state: ServiceState;
    size?: number;
  }
  let { state, size = 9 }: Props = $props();

  const colour: Record<ServiceState, string> = {
    stopped: 'bg-dust',
    starting: 'bg-amber',
    running: 'bg-celadon animate-breathe',
    stopping: 'bg-amber',
    crashed: 'bg-ember',
    external: 'bg-slip',
  };
</script>

<span
  class="inline-block shrink-0 rounded-full {colour[state]}"
  style:width="{size}px"
  style:height="{size}px"
  role="img"
  aria-label={state}
></span>
