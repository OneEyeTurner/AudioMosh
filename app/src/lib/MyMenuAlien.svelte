<script lang="ts">
  // Your own alien at work on top of the menu you have open, so you see what friends see: they see
  // it at the control that opens this menu. It sits on the dialog's top edge and scans it. A modal
  // dialog draws in the top layer, over the room's overlay, so each takeover dialog holds one of
  // these. It shows only in a room, and only while "Show the room when I'm in a menu" is on.
  import { onMount } from "svelte";
  import { store } from "./store.svelte";
  import { findMember } from "./util";
  import WorkingAlien from "./WorkingAlien.svelte";
  import { decode } from "./look";

  let anchor: HTMLElement;
  let box = $state<DOMRect | null>(null);

  onMount(() => {
    const dlg = anchor.closest("dialog");
    if (!dlg) return;
    const measure = () => (box = dlg.getBoundingClientRect());
    // The dialog opens after this mounts, and moves when the window does.
    const ro = new ResizeObserver(measure);
    ro.observe(dlg);
    addEventListener("resize", measure);
    measure();
    return () => {
      ro.disconnect();
      removeEventListener("resize", measure);
    };
  });

  const me = $derived(store.phase === "room" && store.settings.menuPresence ? findMember(store.view, store.view?.me ?? -1) : undefined);
  // Over the top edge, right of the middle, clear of the close button. A window too short for room
  // above puts it inside the dialog's head, scanning down.
  const spot = $derived.by(() => {
    if (!box || box.width === 0) return null;
    const x = box.left + box.width * 0.62;
    const half = Math.min(60, box.width * 0.16);
    const above = box.top >= 62;
    const y = above ? box.top - 30 : box.top + 24;
    const edge = above ? box.top + 1 : box.top + 54;
    return { at: { x, y }, edge: { x1: x - half, x2: x + half, y: edge } };
  });
</script>

<span bind:this={anchor} hidden></span>
{#if me && spot}
  <span class="mine" data-testid="my-menu-alien"><WorkingAlien look={decode(me.look, me.avatar)} seed={me.idx} at={spot.at} edge={spot.edge} /></span>
{/if}

<style>
  .mine { display: contents; }
  .mine :global(.alien) { animation: drop-in 360ms ease-out; }
  @keyframes drop-in { from { opacity: 0; translate: 0 -10px; } }
</style>
