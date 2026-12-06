<script lang="ts">
  import { store } from "./store.svelte";
  import { vars } from "./actions";

  let { member, source, label, testid }: { member: number; source: number; label: string; testid?: string } = $props();
  const pct = $derived(Math.round(store.volume(member, source) * 100));
</script>

<label class="vol">
  <span class="sr-only">Volume for <bdi>{label}</bdi></span>
  <input
    class="range"
    type="range"
    min="0"
    max="200"
    step="1"
    data-testid={testid ?? `volume-${member}-${source}`}
    value={pct}
    use:vars={{ "--fill": `${pct / 2}%` }}
    oninput={(e) => void store.setVolume(member, source, e.currentTarget.valueAsNumber / 100)}
  />
  <span class="pct num muted">{pct}%</span>
</label>

<style>
  .vol { display: flex; align-items: center; gap: 8px; min-width: 0; flex: 1; }
  .pct { width: 4ch; text-align: right; font-size: 12px; }
</style>
