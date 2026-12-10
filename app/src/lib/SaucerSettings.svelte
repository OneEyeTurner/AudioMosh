<script lang="ts">
  // "Park the aliens" and "Keep aliens off the controls", after Motion in Settings, Appearance. Both
  // are this device's own and leave Motion as it is: the room is told nothing.
  import { store } from "./store.svelte";
</script>

<label class="check">
  <input
    type="checkbox"
    data-testid="park-aliens"
    checked={store.settings.parkAliens}
    onchange={(e) => void store.saveSettings({ parkAliens: e.currentTarget.checked })}
  />
  <span>
    <span class="setting-label">Park the aliens</span>
    <span class="help">Saucers stay where they sit and nothing flies across the window. Aliens still dance and talk.</span>
  </span>
</label>

<label class="check">
  <input
    type="checkbox"
    data-testid="aliens-off-controls"
    checked={store.settings.aliensOffControls}
    onchange={(e) => void store.saveSettings({ aliensOffControls: e.currentTarget.checked })}
  />
  <span>
    <span class="setting-label">Keep aliens off the controls</span>
    <span class="help">Saucers fly behind buttons, text and the chat instead of over them.</span>
  </span>
</label>

<style>
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
</style>
