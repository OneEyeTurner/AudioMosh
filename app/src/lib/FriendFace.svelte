<script lang="ts">
  // A friend's Discord picture, or their initial on a color when there is none. Rust sends the
  // picture as image data, since the page may load no remote image.
  import { initial, tone, type FriendSeen } from "./friends";

  let { friend, size = 32 }: { friend: FriendSeen; size?: number } = $props();
</script>

{#if friend.picture}
  <img class="face" src={friend.picture} width={size} height={size} alt="" />
{:else}
  <span class="face initial tone-{tone(friend.key, 6)}" style:width="{size}px" style:height="{size}px" style:font-size="{size * 0.45}px" aria-hidden="true">{initial(friend.name)}</span>
{/if}

<style>
  .face { flex: none; display: block; border-radius: 50%; object-fit: cover; }
  .initial { display: grid; place-items: center; color: #fff; font-weight: 600; line-height: 1; }
  .tone-0 { background: #5865f2; }
  .tone-1 { background: #3b7d4f; }
  .tone-2 { background: #b45309; }
  .tone-3 { background: #be185d; }
  .tone-4 { background: #0e7490; }
  .tone-5 { background: #7c3aed; }
</style>
