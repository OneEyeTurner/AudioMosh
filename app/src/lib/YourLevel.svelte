<script lang="ts">
  import { store } from "./store.svelte";
  import { percent } from "./seats";
  import Icon from "./Icon.svelte";
  import LevelSlider from "./LevelSlider.svelte";

  // My level for the whole Multi stage. It turns the mix up or down on this device only, and it is
  // saved with the settings. `ownRow`: the card is narrow, so it takes the full width of its own row.
  let { ownRow }: { ownRow: boolean } = $props();
  let draft = $state<number | null>(null);
  const level = $derived(draft ?? store.settings.stageLevel);
</script>

<div class="mylevel" class:own={ownRow} role="group" aria-labelledby="mylevel-name" data-testid="your-level">
  <Icon name="headphones" size={18} />
  <span class="t"><b id="mylevel-name">Your level</b><span class="muted">Only you, on this device</span></span>
  <LevelSlider
    tone="local"
    value={level}
    max={200}
    label="Your level"
    valuetext={`${percent(level)}, only you hear this change`}
    testid="your-level-slider"
    oninput={(v) => {
      draft = v;
      store.dragStageLevel(v);
    }}
    onchange={(v) => {
      store.releaseStageLevel(v);
      draft = null;
    }}
  />
</div>

<style>
  .mylevel { display: flex; align-items: center; gap: 10px; padding: 6px 12px; border: 1px solid var(--border); border-radius: 12px; background: var(--surface-2); flex: 0 1 380px; min-width: 0; }
  .mylevel > :global(svg) { color: var(--accent-text); flex: none; }
  .t { display: flex; flex-direction: column; font-size: 12px; line-height: 1.25; flex: none; }
  .t b { font-weight: 600; }
  .mylevel :global(.level) { min-width: 120px; }
  .mylevel.own { flex-basis: 100%; }
</style>
