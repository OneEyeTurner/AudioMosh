<script lang="ts">
  // The dot by a member's name, in the color of their name tag in the sky: their skin's hue, kept
  // readable on the room. The name says who; the dot is only a hint, so screen readers skip it.
  import type { Avatar } from "./avatar";
  import { skinTag } from "./legibility";
  import { decode } from "./look";
  import { theme } from "./theme.svelte";

  let { look, avatar }: { look: number[]; avatar: Avatar } = $props();
</script>

<span class="dot" aria-hidden="true" style:background={skinTag(decode(look, avatar), theme.name)}></span>

<style>
  .dot { display: inline-block; width: 8px; height: 8px; margin-right: 5px; border-radius: 50%; vertical-align: 1px; }
</style>
