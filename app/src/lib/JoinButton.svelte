<script lang="ts">
  import { store } from "./store.svelte";
  import { rowState } from "./join";
  import Icon from "./Icon.svelte";

  // The button on one of my own sources in Multi: Join, Leave, Swap in, or a disabled Stage full.
  // `join.ts` decides which. It draws nothing for a source that is not mine, or outside Multi.
  let { member, source, label, testid }: { member: number; source: number; label: string; testid?: string } = $props();

  const state = $derived(store.view ? rowState(store.view, member, source) : null);
  const id = $derived(testid ?? `join-${member}-${source}`);
</script>

{#if state?.action === "join"}
  <button class="btn btn-sm btn-primary" data-testid={id} aria-label={`Join the stage with ${label}`} onclick={() => void store.takeStage(member, source)}><Icon name="plus" size={14} />Join</button>
{:else if state?.action === "swap"}
  <button class="btn btn-sm btn-primary" data-testid={id} aria-label={`Swap ${label} into your seat`} title="Takes your seat and keeps its place and level" onclick={() => void store.takeStage(member, source)}>Swap in</button>
{:else if state?.action === "leave"}
  <button class="btn btn-sm" data-testid={id} aria-label={`Leave the stage with ${label}`} onclick={() => void store.leaveStage({ member, source })}><Icon name="leave" size={14} />Leave</button>
{:else if state?.action === "full"}
  <button class="btn btn-sm" data-testid={id} aria-label={`Stage full, ${label} cannot join`} title="Four seats are taken" disabled>Stage full</button>
{/if}
