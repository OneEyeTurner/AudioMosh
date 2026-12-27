<script lang="ts">
  import FavoriteRow from "../../../src/lib/FavoriteRow.svelte";
  import { favorites, library } from "../../fixtures/world";

  let { inRoom = true, selected = false, active = false }: { inRoom?: boolean; selected?: boolean; active?: boolean } = $props();
  const rows = favorites();
</script>

<div role="listbox" aria-label="Favorites">
  {#each rows as f, pos (f.key)}
    <FavoriteRow {f} {pos} size={rows.length} words={[]} cover={undefined} active={active && pos === 0} selected={selected && pos < 2} entries={library().entries} {inRoom} now={Date.now()} />
  {/each}
</div>

<style>
  div { width: min(560px, 90vw); }
</style>
