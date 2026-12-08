<script lang="ts">
  import { store } from "./store.svelte";
  import { findMember } from "./util";

  // Solo makes the room go quiet, so it says why, and what brings the room back.
  const v = $derived(store.view!);
  const solo = $derived(store.listen.kind === "solo" ? store.listen : null);
  const owner = $derived(solo ? findMember(v, solo.member) : undefined);
  const source = $derived(owner?.sources.find((s) => s.id === solo?.source));
</script>

{#if solo}
  <p class="note muted" data-testid="listen-solo-note">You hear only {#if owner && source}<b><bdi>{owner.name}</bdi> / <bdi>{source.label}</bdi></b>{:else}the solo source{/if}. Pick Stage to hear the room again.</p>
{/if}

<style>
  .note { font-size: 13px; }
  b { color: var(--text); font-weight: 600; }
</style>
