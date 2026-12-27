<script lang="ts">
  import type { LatencyView } from "../../../src/lib/api";
  import LatencyBars from "../../../src/lib/LatencyBars.svelte";

  const rows: LatencyView[] = [
    { member: 1, heardMs: 60, level: "good", networkMs: 20, ownMs: 40 },
    { member: 2, heardMs: 180, level: "fair", networkMs: 90, ownMs: 90 },
    { member: 3, heardMs: 420, level: "poor", networkMs: 320, ownMs: 100 },
    { member: 4, heardMs: 45, level: "good", networkMs: 45, ownMs: null },
  ];
</script>

<div>
  {#each rows as latency (latency.member)}
    <span>{latency.level}</span><LatencyBars {latency} you={false} idx={latency.member} />
  {/each}
</div>

<style>
  div { display: grid; grid-template-columns: auto auto; gap: 12px 16px; align-items: center; justify-items: start; }
</style>
