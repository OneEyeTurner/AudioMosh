<script lang="ts">
  import { store } from "./store.svelte";
</script>

<label class="check">
  <input
    type="checkbox"
    data-testid="settings-remember-share"
    checked={store.settings.rememberShare}
    onchange={(e) => void store.saveSettings({ rememberShare: e.currentTarget.checked })}
  />
  <span>
    <span class="setting-label">Remember the apps I share</span>
    <span class="help">Share ticks them again next time, if they are playing.</span>
  </span>
</label>

<label class="check">
  <input
    type="checkbox"
    data-testid="settings-room-control"
    checked={store.settings.roomControl}
    onchange={(e) => void store.saveSettings({ roomControl: e.currentTarget.checked })}
  />
  <span>
    <span class="setting-label">Let the room control my player</span>
    <span class="help">While a player you share is on stage, everyone in the room can press Previous, Play or pause, and Next on it. The host and you always can. A change applies to your live shares at once.</span>
  </span>
</label>

<style>
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  .check + .check { margin-top: 12px; }
</style>
