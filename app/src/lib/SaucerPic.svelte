<script lang="ts">
  // A saucer at rest at any width, its rider in the dome and its trail behind it: the maker's
  // preview, its tiles and its "in the sky" figure. `Saucer` draws in a 120 x 100 box, so this
  // scales that box down. The trail leaves the box on the left, so a picture that holds a trail
  // needs room beside it.
  import Saucer from "./Saucer.svelte";
  import type { Mood } from "./avatar";
  import type { Look } from "./look";
  import type { SaucerLook } from "./saucer";

  interface Props {
    look: Look;
    saucer: SaucerLook;
    /** The width of the saucer's box in CSS pixels. The picture is a sixth shorter than wide. */
    width: number;
    seed?: number;
    mood?: Mood;
  }
  let { look, saucer, width, seed = 0, mood = "idle" }: Props = $props();
  const k = $derived(width / 120);
</script>

<div class="pic" style:width="{width}px" style:height="{(width * 100) / 120}px">
  <div class="box" style:transform="scale({k})"><Saucer {look} {saucer} {seed} {mood} /></div>
</div>

<style>
  .pic { position: relative; flex: none; }
  .box { position: absolute; left: 0; top: 0; width: 120px; height: 100px; transform-origin: 0 0; }
</style>
