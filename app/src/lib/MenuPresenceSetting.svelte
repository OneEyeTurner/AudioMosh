<script lang="ts">
  // "Show the room when I'm in a menu", in the "Your alien" group of Settings, Profile. Off, the room
  // is told nothing about your menus, and your alien stays on your card.
  import { store } from "./store.svelte";
</script>

<label class="check">
  <input
    type="checkbox"
    data-testid="settings-menu-presence"
    checked={store.settings.menuPresence}
    onchange={(e) => void store.saveSettings({ menuPresence: e.currentTarget.checked })}
  />
  <span>
    <span class="setting-label">Show the room when I'm in a menu</span>
    <span class="help">While Settings, the Library, Favorites, Share, Invite links, the Sequencer or Temperament cover your room, friends see your alien at the button that opens it. They see which menu, never what is in it.</span>
  </span>
</label>

<style>
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
</style>
