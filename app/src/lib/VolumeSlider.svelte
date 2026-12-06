<script lang="ts">
  import { store } from "./store.svelte";
  import { vars } from "./actions";

  let { member, source, label, testid }: { member: number; source: number; label: string; testid?: string } = $props();
  const pct = $derived(Math.round(store.volume(member, source) * 100));
</script>

<label class="vol">
  <span class="sr-only">Volume for <bdi>{label}</bdi></span>
  <input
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
  input { flex: 1; min-width: 0; height: 18px; margin: 0; background: transparent; appearance: none; -webkit-appearance: none; }
  input::-webkit-slider-runnable-track {
    height: 4px; border-radius: 2px;
    background: linear-gradient(to right, var(--accent) var(--fill, 50%), var(--border) var(--fill, 50%));
  }
  input::-webkit-slider-thumb {
    -webkit-appearance: none; width: 14px; height: 14px; margin-top: -5px; border-radius: 50%;
    background: var(--text); border: 2px solid var(--accent);
  }
  input::-moz-range-track { height: 4px; border-radius: 2px; background: var(--border); }
  input::-moz-range-progress { height: 4px; border-radius: 2px; background: var(--accent); }
  input::-moz-range-thumb { width: 10px; height: 10px; border-radius: 50%; background: var(--text); border: 2px solid var(--accent); }
</style>
