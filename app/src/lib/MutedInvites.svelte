<script lang="ts">
  import { onMount, tick } from "svelte";
  import * as api from "./api";
  import type { FriendSeen } from "./friends";
  import FriendFace from "./FriendFace.svelte";

  // The friends whose invites this member muted from a card. Settings mounts this each time it
  // opens, and nothing can mute while it is open.
  // Null until Rust says: it loads their pictures first.
  let muted = $state.raw<FriendSeen[] | null>(null);
  let error = $state("");
  let heading: HTMLElement | undefined = $state();

  const failed = (e: unknown) => (error = e instanceof Error ? e.message : String(e));
  onMount(() => void api.mutedInvites().then((friends) => (muted = friends), failed));

  async function unmute(id: string) {
    error = "";
    try {
      await api.unmuteFriendInvites(id);
    } catch (e) {
      failed(e);
      return;
    }
    const at = muted?.findIndex((f) => f.key === id) ?? 0;
    muted = muted?.filter((f) => f.key !== id) ?? null;
    // The pressed button is gone, so the focus goes to the row that took its place.
    await tick();
    const buttons = heading?.parentElement?.querySelectorAll("button");
    if (buttons?.length) buttons[Math.min(at, buttons.length - 1)].focus();
    else heading?.focus();
  }
</script>

<div class="muted-invites" data-testid="muted-invites">
  <h5 bind:this={heading} tabindex="-1">Muted invites</h5>
  {#if muted?.length}
    <ul>
      {#each muted as f (f.key)}
        <li>
          <FriendFace friend={f} size={24} />
          <span class="name"><bdi>{f.name}</bdi></span>
          <button type="button" class="btn btn-sm" data-testid={`unmute-${f.key}`} aria-label={`Unmute invites from ${f.name}`} onclick={() => void unmute(f.key)}>Unmute</button>
        </li>
      {/each}
    </ul>
  {:else if muted && !error}
    <p class="muted help">You have muted nobody. A friend's invite has Mute in its menu.</p>
  {/if}
  {#if error}<p class="inline-error" role="alert"><bdi>{error}</bdi></p>{/if}
</div>

<style>
  .muted-invites { display: flex; flex-direction: column; gap: 6px; }
  h5 { margin: 0; font-size: 13px; font-weight: 500; }
  .help { font-size: 13px; }
  ul { display: flex; flex-direction: column; gap: 6px; }
  li { display: flex; align-items: center; gap: 10px; font-size: 13px; }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
