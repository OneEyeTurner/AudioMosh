<script lang="ts">
  import { favorites } from "./favorites.svelte";
  import Icon from "./Icon.svelte";
</script>

<button type="button" class="icon-btn" data-testid="favorites-button" aria-label="Favorites" aria-haspopup="dialog" title="All your favorites" onclick={() => favorites.show()}>
  <Icon name="favorites" size={18} />
</button>
