<script lang="ts">
  import { store, type MyShare } from "./store.svelte";
  import { QUEUE_SOURCE, findMember } from "./util";

  // What the hand-off holds of one of my shares, and for whom: "Cider paused while Bo is on stage".
  // The caller checks that something is held.
  let { share }: { share: MyShare } = $props();

  /** Who holds the stage: a member's name, or my own queue. */
  const holder = $derived.by<{ name: string } | "queue" | null>(() => {
    const v = store.view;
    if (!v?.stage) return null;
    if (v.stage.member === v.me) return v.stage.source === QUEUE_SOURCE ? "queue" : null;
    const m = findMember(v, v.stage.member);
    return m ? { name: m.name } : null;
  });
  const verb = $derived(store.handoff[share.id]?.held === "paused" ? "paused" : "muted");
</script>

{#if share.kind === "system"}{`Your players ${verb}`}{:else}<bdi>{share.label}</bdi>{` ${verb}`}{/if}{#if holder === "queue"}{" while your queued track plays"}{:else if holder}{" while "}<bdi>{holder.name}</bdi>{" is on stage"}{/if}
