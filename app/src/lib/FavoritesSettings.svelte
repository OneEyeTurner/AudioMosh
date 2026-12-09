<script lang="ts">
  import { store } from "./store.svelte";
  import { favorites } from "./favorites.svelte";

  // The manager is the one place to manage favorites. It replaces Settings, which closes first.
  function openManager() {
    store.settingsOpen = false;
    store.settingsAt = null;
    favorites.show();
  }
</script>

{#if store.favorites.length === 0}
  <p class="muted" data-testid="favorites-empty">Songs you heart on the stage show here. They stay on this computer.</p>
{:else}
  <p class="muted" data-testid="favorites-count">
    {store.favorites.length === 1 ? "1 song" : `${store.favorites.length} songs`} on this computer.
  </p>
{/if}
<div class="actions">
  <button type="button" class="btn btn-sm" data-testid="favorites-open" aria-haspopup="dialog" onclick={openManager}>Open Favorites</button>
</div>

<style>
  .actions { display: flex; margin-top: 8px; }
</style>
