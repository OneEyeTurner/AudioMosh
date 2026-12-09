<script lang="ts">
  import { favorites } from "./favorites.svelte";
  import Icon from "./Icon.svelte";
</script>

<!-- Three lines and a small heart, so it never reads as the heart that saves the song on stage.
     The manager returns focus to it when it closes. -->
<button type="button" class="icon-btn" data-testid="favorites-button" aria-label="Favorites" aria-haspopup="dialog" title="All your favorites" onclick={() => favorites.show()}>
  <Icon name="favorites" size={18} />
</button>
