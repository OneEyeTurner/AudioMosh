<script lang="ts">
  import { store } from "./store.svelte";
</script>

<!-- The body of the Discord section in Settings.svelte. -->
<label class="check">
  <input
    type="checkbox"
    data-testid="presence-toggle"
    checked={store.settings.discordPresence}
    onchange={(e) => void store.saveSettings({ discordPresence: e.currentTarget.checked })}
  />
  <span>
    <span class="setting-label">Show AudioMosh on my Discord profile</span>
    <span class="help">Friends see that you are in a room and how many people are in it, never the invite, names or songs.</span>
  </span>
</label>

<style>
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
</style>
