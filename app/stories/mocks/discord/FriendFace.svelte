<script lang="ts">
  // A friend's alien. With live status on, a dot in its corner says what Discord says.
  import Avatar from "../../../src/lib/Avatar.svelte";
  import { decode } from "../../../src/lib/look";
  import { avatar, look } from "../../fixtures/room";
  import { STATUS, type Friend } from "./friends";

  let { friend, size = 32, live = false }: { friend: Friend; size?: number; live?: boolean } = $props();
</script>

<span class="face">
  <Avatar look={decode(look(friend.alien), avatar(friend.alien))} {size} seed={friend.alien} />
  {#if live}<span class="status {friend.status}" title={STATUS[friend.status]}><span class="sr-only">{STATUS[friend.status]}</span></span>{/if}
</span>

<style>
  .face { position: relative; flex: none; display: grid; }
  .status { position: absolute; right: -2px; bottom: -2px; width: 11px; height: 11px; border-radius: 50%; box-shadow: 0 0 0 2px var(--bg); }
  .status.online { background: var(--green); }
  .status.idle { background: var(--amber); }
  .status.dnd { background: var(--red); }
</style>
