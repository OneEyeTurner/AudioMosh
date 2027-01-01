<script lang="ts">
  import { onDestroy } from "svelte";
  import { store } from "./store.svelte";
  import { leaveRoomLabel, inviteSentence, type FriendInviteView } from "./friendInvites";
  import { pop } from "./popovers.svelte";
  import FriendFace from "./FriendFace.svelte";

  let { invite, busy }: { invite: FriendInviteView; busy: boolean } = $props();
  const id = $derived(invite.from.key);
  const said = $derived(inviteSentence(invite.to));
  const menu = $derived(`invite-from-${id}`);

  // Joining leaves the room I host, so with others in it Join asks once more.
  const others = $derived(store.phase === "room" && store.view && store.view.me === store.view.host ? store.view.members.length - 1 : 0);
  let armed = $state(false);
  const confirming = $derived(armed && others > 0);

  function join(e: MouseEvent) {
    if (others > 0 && !armed) {
      armed = true;
      // Blur takes the question back, and WebKit does not focus a clicked button.
      (e.currentTarget as HTMLButtonElement).focus();
      return;
    }
    // The second click of a double click has not read the question.
    if (confirming && e.detail > 1) return;
    armed = false;
    void store.joinFriendInvite(id);
  }

  onDestroy(() => {
    if (pop.open === menu) pop.close();
  });
</script>

<svelte:window onclick={pop.onclick} onkeydown={pop.onkeydown} />

<div class="invite" role="status" data-testid={`friend-invite-${id}`}>
  <div class="line">
    <FriendFace friend={invite.from} size={36} />
    <div>
      <p><b><bdi>{invite.from.name}</bdi></b> {said.before}{#if said.host !== null}<bdi>{said.host}</bdi>{/if}{said.after} · <span class="num">{invite.count}/{invite.cap}</span></p>
      {#if said.mayWait}<p class="muted small">You may need to wait for the host to let you in.</p>{/if}
    </div>
  </div>
  <div class="row">
    <button type="button" class="btn btn-primary join" data-testid={`friend-invite-join-${id}`} disabled={busy} onclick={join} onblur={() => (armed = false)} onkeydown={(e) => { if (e.key === "Escape") armed = false; }}>{confirming ? leaveRoomLabel(others, store.continuesWith) : "Join"}</button>
    <button type="button" class="btn" data-testid={`friend-invite-dismiss-${id}`} disabled={busy} onclick={() => void store.dismissFriendInvite(id)}>Not now</button>
    <div class="more" use:pop.box={menu} onfocusout={pop.onfocusout}>
      <button type="button" class="btn dots" data-pop data-testid={`friend-invite-more-${id}`} aria-label={`More options for ${invite.from.name}'s invite`} aria-expanded={pop.open === menu} onclick={() => pop.toggle(menu)}>⋯</button>
      {#if pop.open === menu}
        <div class="menu card">
          <button type="button" data-testid={`friend-invite-mute-${id}`} aria-label={`Mute invites from ${invite.from.name}`} onclick={() => { pop.close(); void store.muteFriendInvites(id); }}>Mute invites from <bdi>{invite.from.name}</bdi></button>
        </div>
      {/if}
    </div>
  </div>
</div>

<style>
  .invite { display: flex; flex-direction: column; gap: 10px; padding: 12px; border-radius: var(--radius-sm); border: 1px solid var(--accent); font-size: 13px; }
  .line { display: flex; align-items: center; gap: 10px; }
  .line p { overflow-wrap: anywhere; }
  .small { font-size: 12px; }
  .row { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  .join { white-space: normal; text-align: center; }
  .more { position: relative; margin-left: auto; }
  .dots { width: var(--control-h); padding: 0; }
  /* As the header draws its menu. */
  .menu { position: absolute; top: calc(100% + 4px); right: 0; z-index: 50; padding: 4px; box-shadow: var(--shadow); width: max-content; max-width: 260px; }
  .menu button { width: 100%; text-align: left; padding: 8px 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text); overflow-wrap: anywhere; }
  .menu button:hover, .menu button:focus-visible { background: var(--surface-2); }
</style>
