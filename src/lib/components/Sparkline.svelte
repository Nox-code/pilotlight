<script lang="ts">
  interface Props {
    values: number[];
    max?: number;
    width?: number;
    height?: number;
    label?: string;
  }
  let { values, max, width = 120, height = 28, label = 'Trend' }: Props = $props();

  const pad = 2;
  const top = $derived(max ?? Math.max(1e-9, ...values));
  const points = $derived.by(() => {
    const n = values.length;
    if (n === 0) return [];
    const step = n > 1 ? (width - pad * 2) / (n - 1) : 0;
    return values.map((v, i): [number, number] => {
      const ratio = Math.min(1, Math.max(0, v / top));
      return [pad + i * step, height - pad - ratio * (height - pad * 2)];
    });
  });
  const line = $derived(points.map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`).join(' '));
  const area = $derived.by(() => {
    const first = points[0];
    const last = points[points.length - 1];
    if (!first || !last) return '';
    return `${first[0].toFixed(1)},${height} ${line} ${last[0].toFixed(1)},${height}`;
  });
</script>

<svg {width} {height} viewBox="0 0 {width} {height}" role="img" aria-label={label} class="text-accent">
  {#if points.length > 1}
    <polygon points={area} fill="currentColor" fill-opacity="0.16" />
    <polyline points={line} fill="none" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round" stroke-linecap="round" />
  {:else}
    <line x1={pad} x2={width - pad} y1={height - pad} y2={height - pad} stroke="var(--color-line)" stroke-width="1" />
  {/if}
</svg>
