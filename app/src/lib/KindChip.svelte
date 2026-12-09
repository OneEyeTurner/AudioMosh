<script lang="ts">
  import Icon from "./Icon.svelte";

  let { live, ownerName }: { live: boolean; ownerName: string } = $props();
</script>

<span class="chip kind" class:live data-testid="stage-kind">
  {#if live}<i class="dot live" aria-hidden="true"></i>Live<span class="sr-only"> share by <bdi>{ownerName}</bdi></span>
  {:else}<Icon name="file" size={11} />Queued<span class="sr-only"> track from <bdi>{ownerName}</bdi></span>{/if}
</span>

<style>
  .kind { flex: none; }
  .kind.live { color: var(--green-text); border-color: var(--green); }
  .kind .dot { width: 6px; height: 6px; }
</style>
