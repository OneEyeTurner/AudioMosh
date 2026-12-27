<script lang="ts">
  import DiscordFace from "../../../src/lib/DiscordFace.svelte";
  import { PICTURES } from "../../fixtures/pictures";

  // An invite row, the friends rail's badge, and your account in Settings.
  let { sizes = [14, 18, 40] }: { sizes?: number[] } = $props();
</script>

{#each sizes as size (size)}
  <div>
    {#each Object.entries(PICTURES) as [name, picture] (name)}<DiscordFace {picture} {name} {size} />{/each}
    <DiscordFace picture={null} name="Zed" {size} />
    <DiscordFace picture={null} {size} />
  </div>
{/each}

<style>
  div { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-bottom: 16px; }
</style>
