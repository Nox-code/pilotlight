<script lang="ts">
  /**
   * The sidebar's flame tile, in the theme's accent. While a service runs it is lit: the flame
   * sways, the tile glows from below and embers rise. Paused (frozen in place, no CPU) while the
   * window is unfocused or hidden; still under reduced motion (app.css). Every animation moves
   * only transform and opacity, so the compositor runs it without repainting.
   */
  import { onMount } from 'svelte';

  let { lit = false }: { lit?: boolean } = $props();

  let focused = $state(true);

  onMount(() => {
    const sync = () => (focused = document.hasFocus() && document.visibilityState === 'visible');
    sync();
    window.addEventListener('focus', sync);
    window.addEventListener('blur', sync);
    document.addEventListener('visibilitychange', sync);
    return () => {
      window.removeEventListener('focus', sync);
      window.removeEventListener('blur', sync);
      document.removeEventListener('visibilitychange', sync);
    };
  });

  const FLAME = 'M12 2.5c.5 3.5 5.5 6 5.5 11a5.5 5.5 0 0 1-11 0c0-2 .8-3.4 2-4.5.2 1.4.8 2.2 1.7 2.7C10 8.5 10.8 5 12 2.5z';
  const EMBERS = [
    { cx: 11, cy: 4, r: 1, dx: -2 },
    { cx: 13.5, cy: 5, r: 0.8, dx: 2 },
    { cx: 12, cy: 3, r: 0.7, dx: -0.5 },
  ];
</script>

<span class="tile relative flex size-8 items-center justify-center overflow-hidden rounded-ctl bg-accent-dim text-accent" class:lit class:paused={!focused} data-lit={lit}>
  <svg
    class="relative z-[1] overflow-visible"
    width="18"
    height="18"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.7"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    {#each EMBERS as e (e.cx)}
      <circle class="ember" cx={e.cx} cy={e.cy} r={e.r} style:--dx="{e.dx}px" />
    {/each}
    <path class="flame" d={FLAME} />
  </svg>
</span>

<style>
  .tile::before {
    content: '';
    position: absolute;
    inset: 0;
    background: radial-gradient(80% 70% at 50% 100%, color-mix(in srgb, var(--color-accent) 55%, transparent), transparent 75%);
    opacity: 0;
    transition: opacity 400ms ease-out;
  }
  .ember {
    fill: currentColor;
    stroke: none;
    opacity: 0;
  }
  .flame {
    transform-box: fill-box;
    transform-origin: 50% 100%;
  }

  .lit::before {
    animation: glow 3s ease-in-out infinite;
  }
  .lit .flame {
    animation: flicker 1.9s ease-in-out infinite;
  }
  .lit .ember {
    animation: rise 2.6s ease-out infinite;
  }
  .lit .ember:nth-of-type(2) {
    animation-delay: 0.9s;
  }
  .lit .ember:nth-of-type(3) {
    animation-delay: 1.7s;
  }
  .paused::before,
  .paused .flame,
  .paused .ember {
    animation-play-state: paused;
  }

  @keyframes glow {
    0%,
    100% {
      opacity: 0.25;
    }
    50% {
      opacity: 0.85;
    }
  }
  @keyframes flicker {
    0%,
    100% {
      transform: scale(1, 1) skewX(0);
    }
    22% {
      transform: scale(0.95, 1.06) skewX(-2.5deg);
    }
    41% {
      transform: scale(1.03, 0.97) skewX(1.5deg);
    }
    63% {
      transform: scale(0.97, 1.04) skewX(2.5deg);
    }
    82% {
      transform: scale(1.02, 0.98) skewX(-1deg);
    }
  }
  @keyframes rise {
    0% {
      opacity: 0;
      transform: translate(0, 0);
    }
    15% {
      opacity: 1;
    }
    100% {
      opacity: 0;
      transform: translate(var(--dx, 0px), -9px);
    }
  }
</style>
