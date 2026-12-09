<script lang="ts">
  import { store } from "./store.svelte";
</script>

<!-- In the Discord category of Settings.svelte, on macOS only. Closing the room's reminder unticks it. -->
<label class="check">
  <input
    type="checkbox"
    data-testid="settings-discord-reminder"
    checked={store.settings.discordShareReminder}
    onchange={(e) => void store.saveSettings({ discordShareReminder: e.currentTarget.checked })}
  />
  <span>
    <span class="setting-label">Show the Discord screen share reminder in rooms</span>
    <span class="help">AudioMosh cannot tell on macOS whether Discord shares your screen with audio. Each room reminds you that if it does, Discord also broadcasts AudioMosh's playback to the call.</span>
  </span>
</label>

<style>
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  /* Spaced as PresenceSetting spaces its own boxes, when it shows above. */
  :global(.check) + .check { margin-top: 12px; }
</style>
