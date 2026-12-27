<script lang="ts">
  import { store } from "./store.svelte";
  import type { FriendInviteView } from "./friendInvites";
  import FriendFace from "./FriendFace.svelte";

  let { invite, busy }: { invite: FriendInviteView; busy: boolean } = $props();
  const id = $derived(invite.from.key);
</script>

<div class="invite" role="status" data-testid={`friend-invite-${id}`}>
  <div class="line">
    <FriendFace friend={invite.from} size={36} />
    <p><b><bdi>{invite.from.name}</bdi></b> invited you to their room · <span class="num">{invite.count}/{invite.cap}</span></p>
  </div>
  <div class="row">
    <button type="button" class="btn btn-primary" data-testid={`friend-invite-join-${id}`} disabled={busy} onclick={() => void store.joinFriendInvite(id)}>Join</button>
    <button type="button" class="btn" data-testid={`friend-invite-dismiss-${id}`} disabled={busy} onclick={() => void store.dismissFriendInvite(id)}>Not now</button>
  </div>
</div>

<style>
  .invite { display: flex; flex-direction: column; gap: 10px; padding: 12px; border-radius: var(--radius-sm); border: 1px solid var(--accent); font-size: 13px; }
  .line { display: flex; align-items: center; gap: 10px; }
  .row { display: flex; gap: 8px; }
</style>
