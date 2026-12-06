<script lang="ts">
  import { store } from "./store.svelte";
</script>

<!-- A section of the Settings panel. Hidden in a build without a Discord application id. -->
{#if store.presenceAvailable}
  <section class="presence" aria-labelledby="presence-title" data-testid="presence-setting">
    <h3 id="presence-title">Discord</h3>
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
  </section>
{/if}

<style>
  .presence { display: flex; flex-direction: column; gap: 6px; }
  h3 { margin: 0; font-size: 13px; font-weight: 600; }
  .toggle { display: flex; align-items: center; gap: 10px; font-weight: 500; cursor: pointer; }
  .toggle input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 0; flex: none; }
  .hint { margin: 0 0 0 26px; font-size: 12px; }
</style>
