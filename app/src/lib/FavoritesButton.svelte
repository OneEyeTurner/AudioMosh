<script lang="ts">
  import { favorites } from "./favorites.svelte";
  import { store } from "./store.svelte";
  import Icon from "./Icon.svelte";

  // A heart's save bumps the button, so the eye follows the song to where it went.
  let bumped = $state(false);
  let seen = store.favoriteSaves;
  $effect(() => {
    if (store.favoriteSaves === seen) return;
    seen = store.favoriteSaves;
    bumped = false;
    requestAnimationFrame(() => (bumped = true));
    const t = setTimeout(() => (bumped = false), 600);
    return () => clearTimeout(t);
  });
</script>

<button type="button" class="icon-btn" class:bump={bumped} data-testid="favorites-button" aria-label="Favorites" aria-haspopup="dialog" title="All your favorites" onclick={() => favorites.show()}>
  <Icon name="favorites" size={18} />
</button>

<style>
  .bump :global(svg) { color: var(--red-text); animation: bump 0.45s ease-out; }
  @keyframes bump { 30% { transform: scale(1.28); } }
</style>
