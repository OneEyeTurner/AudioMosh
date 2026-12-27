<script lang="ts">
  import { PICKER_ORDER } from "../../../src/lib/bubbles";
  import ReactionPop from "../../../src/lib/ReactionPop.svelte";

</script>

<!-- In the room a badge fades after 2.6 s. Here it holds still, to be looked at. -->

<div>
  {#each PICKER_ORDER as reaction, i (reaction)}<ReactionPop pop={{ id: i, from: 1, reaction, until: 0 }} />{/each}
</div>

<style>
  div { display: flex; gap: 12px; }
  div :global(i) { animation: none; }
</style>
