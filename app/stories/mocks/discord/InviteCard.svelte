<script lang="ts">
  // A mock of the lobby card for a friend's invite, drawn as the lobby draws an opened invite link.
  // The buttons do nothing.
  import FriendFace from "./FriendFace.svelte";
  import type { FriendRoom } from "./friends";

  let { room }: { room: FriendRoom } = $props();
  const from = $derived(room.friends[0]);
</script>

<div class="invite" role="status">
  <div class="line">
    <FriendFace friend={from} size={36} />
    <p><b><bdi>{from.name}</bdi></b> invited you to their room · <span class="num">{room.count}/{room.cap}</span></p>
  </div>
  <div class="row">
    <button type="button" class="btn btn-primary">Join</button>
    <button type="button" class="btn">Not now</button>
  </div>
</div>

<style>
  .invite { display: flex; flex-direction: column; gap: 10px; padding: 12px; border-radius: var(--radius-sm); border: 1px solid var(--accent); font-size: 13px; }
  .line { display: flex; align-items: center; gap: 10px; }
  .row { display: flex; gap: 8px; }
</style>
