<script lang="ts">
  import { library } from "./library.svelte";
  import Icon from "./Icon.svelte";

  /** `icon`: the lobby's round button beside the gear. Otherwise a small labelled button. */
  let { icon = false }: { icon?: boolean } = $props();
</script>

<!-- The lobby and the queue panel each show one. The library returns focus to it when it closes. -->
{#if icon}
  <button type="button" class="icon-btn" data-testid="library-button" data-opens="library" aria-label="Library" aria-haspopup="dialog" title="Library" onclick={() => library.show()}><Icon name="library" size={18} /></button>
{:else}
  <button type="button" class="btn btn-sm" data-testid="library-button" data-opens="library" aria-haspopup="dialog" onclick={() => library.show()}><Icon name="library" size={14} />Library</button>
{/if}
