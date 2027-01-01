<script lang="ts">
  import { store } from "./store.svelte";
  import MutedInvites from "./MutedInvites.svelte";
</script>

<!-- The Friends group of the Discord category in Settings.svelte. -->
<div class="group" role="group" aria-labelledby="settings-group-friends">
  <h4 id="settings-group-friends" class="card-title">Friends</h4>
  <label class="check">
    <input
      type="checkbox"
      data-testid="friends-walk-in-toggle"
      checked={store.settings.friendsWalkIn}
      onchange={(e) => void store.saveSettings({ friendsWalkIn: e.currentTarget.checked })}
    />
    <span>
      <span class="setting-label">Friends can walk in</span>
      <span class="help">A Discord friend joins your room without asking while it has space. Everyone else still knocks. Off: a friend who sees your room asks first, and you let them in.</span>
    </span>
  </label>
  <MutedInvites />
</div>

<style>
  /* As PresenceSetting draws its boxes. The group is spaced as Settings spaces its own. */
  .group { display: flex; flex-direction: column; gap: 14px; }
  .group + :global(.group) { margin-top: 12px; }
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
</style>
