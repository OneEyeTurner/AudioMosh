<script lang="ts">
  // Friends list C: a slim strip of faces at the window's edge. Pointing at one, or clicking it,
  // opens a card beside it. The buttons in the card do nothing.
  import { untrack } from "svelte";
  import Icon from "../../../src/lib/Icon.svelte";
  import DiscordFace from "./DiscordFace.svelte";
  import FriendFace from "./FriendFace.svelte";
  import SignIn from "./SignIn.svelte";
  import { STATUS, type Friend, type FriendsView } from "./friends";

  /** `open` names the room's host or the friend whose card starts open. */
  let { view, open = null }: { view: FriendsView; open?: string | null } = $props();

  // A click pins a card. Pointing at another face shows that one until the pointer leaves the strip.
  let pinned = $state(untrack(() => open));
  let pointed = $state<string | null>(null);
  const shown = $derived(pointed ?? pinned);
  const pin = (key: string) => (pinned = pinned === key ? null : key);
</script>

{#snippet discord(f: Friend)}
  <span class="discord">
    <DiscordFace name={f.name} size={18} />
    <span class="muted small"><bdi>{f.handle}</bdi> on Discord</span>
  </span>
{/snippet}

<aside class="friends" aria-label="Friends" onpointerleave={() => (pointed = null)}>
  {#if view.kind === "signedOut"}
    <div class="item">
      <button type="button" class="face signin" aria-label="Friends" aria-expanded={shown === "signin"} onpointerenter={() => (pointed = "signin")} onclick={() => pin("signin")}><Icon name="users" size={18} /></button>
      {#if shown === "signin"}<div class="card detail"><span class="title">Friends</span><SignIn /></div>{/if}
    </div>
  {:else}
    {#each view.rooms as r (r.host)}
      {@const full = r.count >= r.cap}
      <div class="item">
        <button type="button" class="room" aria-label={`${r.host}'s room, ${r.count} of ${r.cap}`} aria-expanded={shown === r.host} onpointerenter={() => (pointed = r.host)} onclick={() => pin(r.host)}>
          {#each r.friends.slice(0, 2) as f (f.name)}<FriendFace friend={f} size={36} />{/each}
          <span class="count num" class:full>{r.count}/{r.cap}</span>
        </button>
        {#if shown === r.host}
          <div class="card detail">
            <span class="title"><bdi>{r.host}</bdi>'s room</span>
            <span class="muted small">{r.count} of {r.cap} in the room</span>
            {#each r.friends as f (f.name)}
              <span class="person">
                <FriendFace friend={f} size={28} />
                <span class="names"><b><bdi>{f.name}</bdi></b>{@render discord(f)}</span>
              </span>
            {/each}
            <button type="button" class="btn" class:btn-primary={!full} disabled={full}>{full ? "Room is full" : "Join"}</button>
          </div>
        {/if}
      </div>
    {:else}
      <div class="item">
        <button type="button" class="face none" aria-label="No friend is in a room" aria-expanded={shown === "none"} onpointerenter={() => (pointed = "none")} onclick={() => pin("none")}><Icon name="headphones" size={18} /></button>
        {#if shown === "none"}
          <div class="card detail"><span class="title">No friend is in a room right now</span><span class="muted small">Host one and they can walk in.</span></div>
        {/if}
      </div>
    {/each}
    {#if view.open.length}<hr />{/if}
    {#each view.open as f (f.name)}
      <div class="item">
        <button type="button" class="face" aria-label={f.name} aria-expanded={shown === f.name} onpointerenter={() => (pointed = f.name)} onclick={() => pin(f.name)}><FriendFace friend={f} size={36} live={view.live} /></button>
        {#if shown === f.name}
          <div class="card detail">
            <span class="person">
              <FriendFace friend={f} size={40} live={view.live} />
              <span class="names"><b><bdi>{f.name}</bdi></b><span class="muted small">Has AudioMosh open</span></span>
            </span>
            {@render discord(f)}
            {#if view.live}<span class="small">{f.activity ? `${STATUS[f.status]} · ${f.activity}` : STATUS[f.status]}</span>{/if}
          </div>
        {/if}
      </div>
    {/each}
  {/if}
</aside>

<style>
  /* Against the window's right edge, under the header's buttons. `.shell` is the positioned
     parent. Nothing clips the strip, so a card can open over the page beside it. */
  .friends { position: absolute; top: 60px; right: 12px; width: 52px; display: flex; flex-direction: column; align-items: center; gap: 8px; padding: 8px 0; }
  .item { position: relative; display: grid; }
  .face, .room { display: grid; justify-items: center; padding: 0; border: 0; background: none; color: var(--text); border-radius: 999px; }
  .room { gap: 4px; padding: 6px 6px 8px; background: var(--row); }
  .room > :global(.face + .face) { margin-top: -12px; }
  .room:hover, .room[aria-expanded="true"] { background: var(--control-hover); }
  .face[aria-expanded="true"], .face:hover { box-shadow: 0 0 0 2px var(--accent); }
  .signin, .none { width: 36px; height: 36px; place-items: center; }
  .signin { color: #fff; background: #5865f2; }
  .none { color: var(--muted); background: var(--row); }
  .count { font-size: 11px; font-weight: 600; color: var(--green-text); }
  .count.full { color: var(--muted); }
  hr { width: 24px; height: 1px; margin: 2px 0; border: 0; background: var(--hairline); }
  .detail {
    position: absolute; top: 0; right: calc(100% + 12px); z-index: 2; width: 232px;
    display: flex; flex-direction: column; gap: 10px; padding: 12px; box-shadow: var(--shadow);
  }
  .title { font-weight: 600; font-size: 14px; }
  .small { font-size: 12px; }
  .title + .small { margin-top: -8px; }
  .person, .discord { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .names { display: flex; flex-direction: column; gap: 2px; min-width: 0; font-size: 13px; }
  .discord { gap: 6px; }
</style>
