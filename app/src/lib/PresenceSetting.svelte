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
    <span class="setting-label">Show AudioMosh on my Discord profile</span>
    <span class="help">Friends see that you are in a room and how many people are in it, never names or songs, and no invite unless you let them ask to join. Turning this off also turns off Ask to join.</span>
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
    <span class="setting-label">Let Discord friends ask to join</span>
    <span class="help">While you host, your profile gets an Ask to Join button, which anyone who can see your activity may use. Everyone who uses it knocks, and you choose Admit or Deny. Turning this off takes the button away at once.</span>
    <span class="help">The button hands out this computer's AudioMosh ID, which is the same in every room you host. Anyone who uses it can recognize this computer later, even if you deny them, and whenever AudioMosh is in a room, hosting or not, they can find its relay server and may learn its IP address.</span>
  </span>
</label>

<style>
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  .check + .check { margin-top: 12px; }
  .check.off { opacity: 0.55; cursor: default; }
</style>
