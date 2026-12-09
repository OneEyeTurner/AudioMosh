<script lang="ts">
  import { store } from "./store.svelte";
  import Icon from "./Icon.svelte";
</script>

<!-- The lobby and the room header each show one. Settings returns focus to it when it closes. -->
<button
  type="button"
  class="icon-btn"
  data-testid="settings-button"
  data-opens="settings favorites"
  aria-label="Settings"
  aria-haspopup="dialog"
  title="Settings"
  onclick={() => (store.settingsOpen = true)}><Icon name="gear" size={18} /></button>
