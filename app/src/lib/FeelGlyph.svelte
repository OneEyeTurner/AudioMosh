<script lang="ts">
  // A feeling's badge glyph, painted in the current color, or a dot for plain. The markup is a
  // constant of `feelings.ts`, never anything a peer sent.
  import { feelingInfo, type FeelingName } from "./feelings";

  let { feeling, size = 14 }: { feeling: FeelingName; size?: number } = $props();
  const glyph = $derived(feelingInfo(feeling).glyph);
</script>

{#if glyph}<svg viewBox="0 0 16 16" width={size} height={size} aria-hidden="true" focusable="false">{@html glyph}</svg>{:else}<span class="dot" aria-hidden="true">•</span>{/if}

<style>
  .dot { line-height: 1; }
</style>
