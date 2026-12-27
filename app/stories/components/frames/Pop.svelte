<script lang="ts">
  import PopPanel from "../../../src/lib/PopPanel.svelte";

  let { width = 280, align = "left" }: { width?: number; align?: "left" | "right" } = $props();
</script>

<div>
  <button class="btn" type="button">Opener</button>
  <PopPanel id="story-pop" label="Example panel" {width} {align}>
    <p>Anything can go in a panel. It drops below the control that opens it.</p>
  </PopPanel>
</div>

<style>
  div { position: relative; width: 340px; height: 160px; }
  p { margin: 8px; }
</style>
