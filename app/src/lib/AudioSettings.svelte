<script lang="ts">
  import { onMount } from "svelte";
  import { store } from "./store.svelte";
  import { vars } from "./actions";
  import { MAX_VOLUME } from "./settings";

  onMount(() => void store.refreshOutputs());

  // The slider moves freely and saves when it is let go.
  let volume = $state(store.settings.volume);
  let sliding = false;
  $effect(() => {
    const saved = store.settings.volume;
    if (!sliding) volume = saved;
  });
  function saveVolume() {
    sliding = false;
    if (volume !== store.settings.volume) void store.saveSettings({ volume });
  }
</script>

<div class="setting">
  <label class="setting-label" for="settings-output">Output device</label>
  <select
    id="settings-output"
    class="input"
    data-testid="settings-output"
    value={store.output ?? ""}
    onchange={(e) => void store.chooseOutput(e.currentTarget.value || null)}
  >
    <option value="">System default</option>
    {#each store.outputDevices as d (d)}<option value={d}>{d}</option>{/each}
  </select>
</div>

<div class="setting">
  <label class="setting-label" for="settings-volume">Starting volume</label>
  <div class="row">
    <input
      id="settings-volume"
      class="range"
      type="range"
      min="0"
      max={MAX_VOLUME}
      step="5"
      data-testid="settings-volume"
      aria-describedby="settings-volume-help"
      aria-valuetext={`${volume}%`}
      bind:value={volume}
      use:vars={{ "--fill": `${(volume / MAX_VOLUME) * 100}%` }}
      oninput={() => (sliding = true)}
      onchange={saveVolume}
    />
    <span class="num muted pct" aria-hidden="true">{volume}%</span>
  </div>
  <p class="help" id="settings-volume-help">Where each stream's volume starts. A stream you set yourself keeps its own.</p>
</div>

<style>
  .row { display: flex; align-items: center; gap: 10px; }
  .pct { width: 5ch; text-align: right; font-size: 12px; }
</style>
