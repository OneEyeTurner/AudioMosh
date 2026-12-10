<script lang="ts">
  import type { Row } from "./ready";
  import { store } from "./store.svelte";
  import Icon from "./Icon.svelte";
  import JoinButton from "./JoinButton.svelte";

  // The mode's one button on a row or a puck: take the stage, vote, or join. Both draw the same button, so a
  // name or a test id never differs between them.
  let { row, size = 16 }: { row: Row; size?: number } = $props();
</script>

{#if row.play?.kind === "take"}
  <button class="icon-btn take" data-testid={`stage-${row.member}-${row.source}`} aria-label={row.play.name} title={row.play.title} disabled={row.play.disabled} onclick={() => void store.takeStage(row.member, row.source)}><Icon name="stage" {size} /></button>
{:else if row.play?.kind === "vote"}
  <button class="icon-btn" data-testid={`vote-${row.member}-${row.source}`} aria-label={row.play.name} title={row.play.title} aria-pressed={row.play.pressed} disabled={row.play.disabled} onclick={() => void store.vote(row.member, row.source)}><Icon name="check" {size} /></button>
{:else if row.play?.kind === "seat"}
  <JoinButton member={row.member} source={row.source} label={row.play.name} />
{/if}

<style>
  .take:not(:disabled) { color: var(--text); }
</style>
