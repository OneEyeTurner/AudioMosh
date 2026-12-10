<script lang="ts">
  import { onMount } from "svelte";
  import { store } from "./store.svelte";
  import { vars } from "./actions";
  import { MAX_VOLUME } from "./settings";

  onMount(() => void store.refreshOutputs());

  // My stage level, the one the stage bar's speaker sets. It plays as the slider moves.
  let level = $state(store.settings.stageLevel);
  let sliding = false;
  $effect(() => {
    const saved = store.settings.stageLevel;
    if (!sliding) level = saved;
  });
  function saveLevel() {
    sliding = false;
    store.releaseStageLevel(level);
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
  <label class="setting-label" for="settings-volume">Stage volume</label>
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
      aria-valuetext={`${level}%`}
      bind:value={level}
      use:vars={{ "--fill": `${(level / MAX_VOLUME) * 100}%` }}
      oninput={(e) => {
        sliding = true;
        store.dragStageLevel(e.currentTarget.valueAsNumber);
      }}
      onchange={saveLevel}
    />
    <span class="num muted pct" aria-hidden="true">{level}%</span>
  </div>
  <p class="help" id="settings-volume-help">How loud the stage plays for you, on this device. The speaker on the stage bar sets the same level.</p>
</div>

<style>
  .row { display: flex; align-items: center; gap: 10px; }
  .pct { width: 5ch; text-align: right; font-size: 12px; }
</style>
