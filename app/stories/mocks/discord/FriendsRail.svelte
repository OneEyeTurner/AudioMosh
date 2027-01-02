<script lang="ts" module>
  /** How many friends in no room the rail shows before it folds the rest into a "+N" chip. */
  export const IDLE_SHOWN = 4;
</script>

<script lang="ts">
  // The friends list: a slim rail of faces at the window's edge. Rooms always show. Friends who
  // only have AudioMosh open fold into a "+N" chip past `IDLE_SHOWN`. Pointing at a face, or
  // clicking it, opens a card beside it. The buttons in the card do nothing.
  import { tick, untrack } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import Icon from "../../../src/lib/Icon.svelte";
  import DiscordFace from "./DiscordFace.svelte";
  import FriendFace from "./FriendFace.svelte";
  import SignIn from "./SignIn.svelte";
  import { STATUS, type Friend, type FriendRoom, type FriendsView } from "./friends";

  interface Props {
    view: FriendsView;
    /** The room's host or the friend whose card starts open. */
    open?: string | null;
    /** Starts with every friend showing. */
    expanded?: boolean;
  }
  let { view, open = null, expanded: startsExpanded = false }: Props = $props();

  let expanded = $state(untrack(() => startsExpanded));
  const idle = $derived(view.kind === "friends" ? view.open : []);
  const live = $derived(view.kind === "friends" && view.live);
  const folds = $derived(idle.length > IDLE_SHOWN);
  const faces = $derived(folds && !expanded ? idle.slice(0, IDLE_SHOWN) : idle);
  const hidden = $derived(idle.length - faces.length);

  // A click pins a card. Pointing at another face shows that one until the pointer leaves the rail.
  // In a window too narrow to hold a card beside the form, only a click opens one.
  const roomy = new MediaQuery("(min-width: 1040px)");
  let pinned = $state(untrack(() => open));
  let pointed = $state<string | null>(null);
  const shown = $derived((roomy.current ? pointed : null) ?? pinned);
  const pin = (key: string) => (pinned = pinned === key ? null : key);

  type Card = { kind: "signin" } | { kind: "none" } | { kind: "room"; room: FriendRoom } | { kind: "friend"; friend: Friend };
  const card = $derived.by((): Card | null => {
    if (view.kind === "signedOut") return shown === "signin" ? { kind: "signin" } : null;
    if (shown === "none") return view.rooms.length ? null : { kind: "none" };
    const room = view.rooms.find((r) => r.host === shown);
    if (room) return { kind: "room", room };
    const friend = faces.find((f) => f.name === shown);
    return friend ? { kind: "friend", friend } : null;
  });

  let rail: HTMLElement;
  let list: HTMLElement;
  let detail = $state<HTMLElement>();

  /** Puts the card level with its face, and keeps it inside the window. */
  function place() {
    const face = [...list.querySelectorAll<HTMLElement>("[data-key]")].find((b) => b.dataset.key === shown);
    if (!detail || !face) return;
    // A pinned face comes out from under the list's edge. A pointed one is already in view.
    if (shown === pinned) face.scrollIntoView({ block: "nearest" });
    const top = rail.getBoundingClientRect().top;
    const lowest = window.innerHeight - 12 - top - detail.offsetHeight;
    detail.style.top = `${Math.max(0, Math.min(face.getBoundingClientRect().top - top, lowest))}px`;
  }
  $effect(() => {
    void [card, detail, expanded];
    place();
  });

  async function fold(to: boolean) {
    expanded = to;
    await tick();
    // The pressed button is gone. Focus goes to the first face it revealed, or back to the chip.
    const next = to ? list.querySelectorAll<HTMLElement>(".idle")[IDLE_SHOWN] : list.querySelector<HTMLElement>(".more");
    next?.focus();
  }
</script>

<svelte:window
  onresize={place}
  onkeydown={(e) => {
    if (e.key === "Escape") pinned = pointed = null;
  }}
/>

{#snippet discord(f: Friend)}
  <span class="discord">
    <DiscordFace name={f.name} size={18} />
    <span class="muted small"><bdi>{f.handle}</bdi> on Discord</span>
  </span>
{/snippet}

<aside bind:this={rail} class="friends" aria-label="Friends" onpointerleave={() => (pointed = null)}>
  <div bind:this={list} class="list" onscroll={place}>
    {#if view.kind === "signedOut"}
      <button type="button" class="face signin" aria-label="Friends" data-key="signin" aria-expanded={shown === "signin"} onpointerenter={() => (pointed = "signin")} onclick={() => pin("signin")}><Icon name="users" size={18} /></button>
    {:else}
      {#each view.rooms as r (r.host)}
        <button type="button" class="room" aria-label={`${r.host}'s room, ${r.count} of ${r.cap}`} data-key={r.host} aria-expanded={shown === r.host} onpointerenter={() => (pointed = r.host)} onclick={() => pin(r.host)}>
          {#each r.friends.slice(0, 2) as f (f.name)}<FriendFace friend={f} size={36} />{/each}
          <span class="count num" class:full={r.count >= r.cap}>{r.count}/{r.cap}</span>
        </button>
      {:else}
        <button type="button" class="face none" aria-label="No friend is in a room" data-key="none" aria-expanded={shown === "none"} onpointerenter={() => (pointed = "none")} onclick={() => pin("none")}><Icon name="headphones" size={18} /></button>
      {/each}
      {#if idle.length}<hr />{/if}
      {#each faces as f (f.name)}
        <button type="button" class="face idle" aria-label={f.name} data-key={f.name} aria-expanded={shown === f.name} onpointerenter={() => (pointed = f.name)} onclick={() => pin(f.name)}><FriendFace friend={f} size={36} {live} /></button>
      {/each}
      {#if hidden}
        <button type="button" class="face more num" aria-label={`Show ${hidden} more ${hidden === 1 ? "friend" : "friends"}`} title="Show all" aria-expanded="false" onpointerenter={() => (pointed = null)} onclick={() => fold(true)}>+{hidden}</button>
      {/if}
    {/if}
  </div>
  {#if folds && expanded}
    <button type="button" class="less" aria-label="Show less" title="Show less" aria-expanded="true" onpointerenter={() => (pointed = null)} onclick={() => fold(false)}><Icon name="chevron" size={16} /></button>
  {/if}

  {#if card}
    <div bind:this={detail} class="card detail">
      {#if card.kind === "signin"}
        <span class="title">Friends</span><SignIn />
      {:else if card.kind === "none"}
        <span class="title">No friend is in a room right now</span><span class="muted small">Host one and they can walk in.</span>
      {:else if card.kind === "room"}
        {@const r = card.room}
        {@const full = r.count >= r.cap}
        <span class="title"><bdi>{r.host}</bdi>'s room</span>
        <span class="muted small">{r.count} of {r.cap} in the room</span>
        {#each r.friends as f (f.name)}
          <span class="person">
            <FriendFace friend={f} size={28} />
            <span class="names"><b><bdi>{f.name}</bdi></b>{@render discord(f)}</span>
          </span>
        {/each}
        <button type="button" class="btn" class:btn-primary={!full} disabled={full}>{full ? "Room is full" : "Join"}</button>
      {:else}
        {@const f = card.friend}
        <span class="person">
          <FriendFace friend={f} size={40} {live} />
          <span class="names"><b><bdi>{f.name}</bdi></b><span class="muted small">Has AudioMosh open</span></span>
        </span>
        {@render discord(f)}
        {#if live}<span class="small">{f.activity ? `${STATUS[f.status]} · ${f.activity}` : STATUS[f.status]}</span>{/if}
      {/if}
    </div>
  {/if}
</aside>

<style>
  /* Against the window's right edge, under the header's buttons. `.shell` is the positioned
     parent. The rail fits beside the form down to the window's least width. Only `.list` scrolls
     and clips, so the card can open over the page beside the rail. */
  .friends { position: absolute; top: 60px; right: 12px; width: 52px; max-height: calc(100% - 72px); display: flex; flex-direction: column; align-items: center; }
  /* The faces fade out at the edges they scroll under. The padding keeps a still list clear of the fade. */
  .list {
    width: 100%; min-height: 0; overflow-y: auto; scrollbar-width: none;
    display: flex; flex-direction: column; align-items: center; gap: 8px; padding: 8px 0 12px; scroll-padding: 8px 0 14px;
    mask-image: linear-gradient(transparent, #000 8px, #000 calc(100% - 12px), transparent);
  }
  .face, .room, .less { flex: none; display: grid; justify-items: center; padding: 0; border: 0; background: none; color: var(--text); border-radius: 999px; }
  .room { gap: 4px; padding: 6px 6px 8px; background: var(--row); }
  .room > :global(.face + .face) { margin-top: -12px; }
  .room:hover, .room[aria-expanded="true"] { background: var(--control-hover); }
  .face[aria-expanded="true"], .face:hover { box-shadow: 0 0 0 2px var(--accent); }
  /* The ring sits inside the list's clipped edge. */
  .list :focus-visible { outline-offset: 1px; }
  .signin, .none, .more { width: 36px; height: 36px; place-items: center; }
  .signin { color: #fff; background: #5865f2; }
  .none { color: var(--muted); background: var(--row); }
  .more { font-size: 12px; font-weight: 600; background: var(--row); }
  .less { width: 36px; height: 24px; place-items: center; color: var(--muted); background: var(--row); }
  .less :global(svg) { transform: rotate(180deg); }
  .more:hover, .less:hover { background: var(--control-hover); color: var(--text); }
  .count { font-size: 11px; font-weight: 600; color: var(--green-text); }
  .count.full { color: var(--muted); }
  hr { flex: none; width: 24px; height: 1px; margin: 2px 0; border: 0; background: var(--hairline); }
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
