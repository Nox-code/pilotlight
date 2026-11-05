<script lang="ts">
  import type { ServiceState } from '../types';

  interface Props {
    state: ServiceState;
    size?: number;
  }
  let { state, size = 9 }: Props = $props();

  const colour: Record<ServiceState, string> = {
    stopped: 'bg-faint',
    starting: 'bg-accent',
    running: 'bg-ok animate-breathe',
    stopping: 'bg-accent',
    crashed: 'bg-danger',
    external: 'bg-info',
  };
</script>

<span
  class="inline-block shrink-0 rounded-full {colour[state]}"
  style:width="{size}px"
  style:height="{size}px"
  role="img"
  aria-label={state}
></span>
