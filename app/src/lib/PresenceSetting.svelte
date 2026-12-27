<script lang="ts">
  import { store } from "./store.svelte";
</script>

<!-- The body of the Discord category in Settings.svelte. -->
<label class="check">
  <input
    type="checkbox"
    data-testid="presence-toggle"
    checked={store.settings.discordPresence}
    onchange={(e) =>
      void store.saveSettings(
        e.currentTarget.checked ? { discordPresence: true } : { discordPresence: false, discordJoin: false },
      )}
  />
  <span>
    <span class="setting-label">Show my room on my Discord profile</span>
    <span class="help">While you are in a room your profile shows that, and how many people are in it, never names or songs.</span>
  </span>
</label>
<label class="check" class:off={!store.settings.discordPresence}>
  <input
    type="checkbox"
    data-testid="presence-join-toggle"
    disabled={!store.settings.discordPresence}
    checked={store.settings.discordJoin}
    onchange={(e) => void store.saveSettings({ discordJoin: e.currentTarget.checked })}
  />
  <span>
    <span class="setting-label">Put a Join button on my profile</span>
    {#if store.discordAccount.kind === "signedIn" && store.discordAccount.friends !== null}
      <span class="help">A friend who presses Join walks in, unless you turn off Friends can walk in. Everyone else knocks, and you choose Admit or Deny.</span>
    {:else}
      <span class="help">Everyone who presses Join knocks, and you choose Admit or Deny.</span>
    {/if}
    <span class="help">The Join button gives this computer's AudioMosh ID to whoever presses it, which can reveal its network address.</span>
  </span>
</label>

<style>
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  .check.off { opacity: 0.55; cursor: default; }
</style>
