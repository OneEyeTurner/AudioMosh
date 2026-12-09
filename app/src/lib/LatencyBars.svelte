<script lang="ts">
  import type { LatencyView } from "./api";
  import { LIT, latencyCounter, latencyName, latencyTitle } from "./latency";

  let { latency, name, you, idx }: { latency: LatencyView; name: string; you: boolean; idx: number } = $props();
  const lit = $derived(LIT[latency.level]);
</script>

<span class="latency {latency.level}" role="img" aria-label={latencyName(latency)} title={latencyTitle(latency, name, you)} data-testid={`latency-${idx}`} data-level={latency.level}>
  <span class="bars">{#each [1, 2, 3] as n (n)}<span class="bar" class:lit={n <= lit} style:height={`${4 + n * 3}px`}></span>{/each}</span>
  <span class="ms num">{latencyCounter(latency)}</span>
</span>

<style>
  .latency { display: inline-flex; align-items: flex-end; gap: 5px; font-size: 11px; line-height: 1; white-space: nowrap; }
  .bars { display: inline-flex; align-items: flex-end; gap: 2px; height: 13px; }
  .bar { width: 3px; border-radius: 1px; background: color-mix(in srgb, var(--muted) 35%, transparent); }
  .good .lit { background: var(--green); }
  .fair .lit { background: var(--amber); }
  .poor .lit { background: var(--red); }
  .good .ms { color: var(--green-text); }
  .fair .ms { color: var(--amber-text); }
  .poor .ms { color: var(--red-text); }
  /* A narrow list keeps the bars; the figure stays in the name and the title. */
  @container crew (max-width: 260px) { .ms { display: none; } }
</style>
