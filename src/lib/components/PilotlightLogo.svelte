<script lang="ts">
  /**
   * The sidebar's pilot-light tile. Idle, only the pilot shows: a small blue core (the theme's
   * info colour) on its burner, under a dim, low outline of the flame. While a service runs the
   * flame rises to full size in the theme's accent and flickers, the core breathes and the tile
   * glows from below. Paused (frozen in place, no CPU) while the window is unfocused or hidden;
   * still under reduced motion (app.css). Every animation moves only transform and opacity, so
   * the compositor runs it without repainting.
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

  // Same geometry as src-tauri/app-icon.svg, on the 24-unit icon grid.
  const FLAME = 'M11.14 19C9.26 18.09 7.22 16.31 7.22 13.46C7.22 9.85 10.88 7.41 12.91 3C13.37 6.4 16.78 9.3 16.78 13.46C16.78 16.31 14.74 18.09 12.86 19Z';
  const CORE = 'M11.29 19C10.17 18.29 9.61 17.22 9.61 16.05C9.61 14.12 11.09 12.8 12.1 10.72C13.02 12.8 14.39 14.12 14.39 16.05C14.39 17.22 13.83 18.29 12.71 19Z';
</script>

<span class="tile relative flex size-8 items-center justify-center overflow-hidden rounded-ctl bg-accent-dim text-accent" class:lit class:paused={!focused} data-lit={lit}>
  <svg
    class="relative z-[1] overflow-visible"
    width="22"
    height="22"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.6"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    <g class="outer"><path class="flame" d={FLAME} /></g>
    <path class="core" d={CORE} />
    <path class="burner" d="M9 21h6" />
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
  .outer {
    transform-box: fill-box;
    transform-origin: 50% 100%;
    transform: scale(0.8);
    opacity: 0.55;
    transition:
      transform 500ms cubic-bezier(0.2, 0.9, 0.3, 1.2),
      opacity 400ms ease-out;
  }
  .flame,
  .core {
    transform-box: fill-box;
    transform-origin: 50% 100%;
  }
  .core {
    fill: var(--color-info);
    stroke: none;
  }
  .burner {
    opacity: 0.6;
  }

  .lit .outer {
    transform: scale(1);
    opacity: 1;
  }
  .lit::before {
    animation: glow 3s ease-in-out infinite;
  }
  .lit .flame {
    animation: flicker 1.9s ease-in-out infinite;
  }
  .lit .core {
    animation: breathe 2.4s ease-in-out infinite;
  }
  .paused::before,
  .paused .flame,
  .paused .core {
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
  @keyframes breathe {
    0%,
    100% {
      transform: scale(1);
    }
    50% {
      transform: scale(0.9, 1.08);
    }
  }
</style>
