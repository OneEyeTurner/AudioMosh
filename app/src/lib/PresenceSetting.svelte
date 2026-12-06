<script lang="ts">
  import { store } from "./store.svelte";
</script>

<!-- The Discord section of Settings, which shows it only when store.presenceAvailable. -->
<div class="presence">
  <label class="toggle">
    <input
      type="checkbox"
      data-testid="presence-toggle"
      aria-describedby="presence-hint"
      checked={store.presence}
      onchange={(e) => void store.setPresence(e.currentTarget.checked)}
    />
    <span>Show AudioMosh on my Discord profile</span>
  </label>
  <p class="muted hint" id="presence-hint">Friends see that you are in a room and how many people are in it, never the invite, names or songs.</p>
</div>

<style>
  .presence { display: flex; flex-direction: column; gap: 6px; font-size: 13px; }
  .toggle { display: flex; align-items: center; gap: 10px; font-weight: 500; cursor: pointer; }
  .toggle input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 0; flex: none; }
  .hint { margin: 0 0 0 26px; font-size: 12px; }
</style>
