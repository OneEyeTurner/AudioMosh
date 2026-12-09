<script lang="ts">
  import type { Snippet } from "svelte";

  // The panel of a top bar popover, under its button.
  let { id, label, align = "left", width, role = "region", children }: { id: string; label: string; align?: "left" | "right"; width: number; role?: string; children: Snippet } = $props();
</script>

<div class="pop" class:right={align === "right"} {id} {role} aria-label={label} style:--w={`${width}px`}>
  {@render children()}
</div>

<style>
  .pop {
    position: absolute; z-index: 50; top: calc(100% + 8px); left: 0; width: min(var(--w), calc(100vw - 24px)); max-height: min(70vh, 560px); overflow: auto;
    padding: 6px; border-radius: 14px; background: var(--surface); border: 1px solid var(--border); box-shadow: var(--shadow);
    animation: drop 0.18s ease-out;
  }
  .pop.right { left: auto; right: 0; }
  @keyframes drop { from { opacity: 0; transform: translateY(-6px); } to { opacity: 1; transform: none; } }
</style>
