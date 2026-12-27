<script lang="ts">
  import ReactionPicker from "../../../src/lib/ReactionPicker.svelte";

  let { hostSpeaks = 29 }: { hostSpeaks?: number } = $props();
</script>

<!-- The picker opens above its button, so this box stands in for the button. -->
<div>
  <ReactionPicker id="story-reactions" {hostSpeaks} onpick={() => {}} onclose={() => {}} />
</div>

<style>
  div { position: relative; width: 210px; height: 1px; margin-top: 180px; }
</style>
