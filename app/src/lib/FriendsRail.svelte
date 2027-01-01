<script lang="ts">
  // The friends list: a slim rail of faces at the window's edge. Rooms always show. Friends who
  // only have AudioMosh open fold into a "+N" chip past `IDLE_SHOWN`. Pointing at a face, or
  // clicking it, opens a card beside it.
  import { tick } from "svelte";
  import { MediaQuery } from "svelte/reactivity";
  import FriendFace from "./FriendFace.svelte";
  import Icon from "./Icon.svelte";
  import { IDLE_SHOWN, door, fold, isFull, moreLabel, roomLabel, roomTitle, type FriendRoom, type FriendSeen, type FriendsView } from "./friends";

  let { view, onjoin }: { view: FriendsView; onjoin: (room: string) => void } = $props();

  let expanded = $state(false);
  const rooms = $derived(view.kind === "friends" ? view.rooms : []);
  const idle = $derived(fold(view.kind === "friends" ? view.open : [], expanded));

  // A click pins a card. Pointing at another face shows that one until the pointer leaves the rail.
  // In a window too narrow to hold a card beside the form, only a click opens one.
  const roomy = new MediaQuery("(min-width: 1040px)");
  let pinned = $state<string | null>(null);
  let pointed = $state<string | null>(null);
  const shown = $derived((roomy.current ? pointed : null) ?? pinned);
  const pin = (key: string) => (pinned = pinned === key ? null : key);

  type Card = { kind: "none" } | { kind: "room"; room: FriendRoom } | { kind: "friend"; friend: FriendSeen };
  const card = $derived.by((): Card | null => {
    if (shown === "none") return rooms.length ? null : { kind: "none" };
    const room = rooms.find((r) => r.key === shown);
    if (room) return { kind: "room", room };
    const friend = idle.faces.find((f) => f.key === shown);
    return friend ? { kind: "friend", friend } : null;
  });

  let rail = $state<HTMLElement>();
  let list = $state<HTMLElement>();
  let detail = $state<HTMLElement>();

  /** Puts the card level with its face, and keeps it inside the window. */
  function place() {
    const face = [...(list?.querySelectorAll<HTMLElement>("[data-key]") ?? [])].find((b) => b.dataset.key === shown);
    if (!rail || !detail || !face) return;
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

  async function setExpanded(to: boolean) {
    expanded = to;
    await tick();
    // The pressed button is gone. Focus goes to the first face it revealed, or back to the chip.
    const next = to ? list?.querySelectorAll<HTMLElement>(".idle")[IDLE_SHOWN] : list?.querySelector<HTMLElement>(".more");
    next?.focus();
  }
</script>

<svelte:window
  onresize={place}
  onkeydown={(e) => {
    if (e.key === "Escape") pinned = pointed = null;
  }}
/>

{#snippet title(room: FriendRoom)}
  {@const t = roomTitle(room)}
  <span class="title">{t.before}<bdi>{t.name}</bdi>{t.after}</span>
{/snippet}

{#if view.kind === "friends"}
  <aside bind:this={rail} class="friends" aria-label="Friends" onpointerleave={() => (pointed = null)}>
    <div bind:this={list} class="list" onscroll={place}>
      {#each rooms as r (r.key)}
        <button type="button" class="room" aria-label={roomLabel(r)} data-key={r.key} aria-expanded={shown === r.key} onpointerenter={() => (pointed = r.key)} onclick={() => pin(r.key)}>
          {#each r.friends.slice(0, 2) as f (f.key)}<FriendFace friend={f} size={36} />{/each}
          <span class="count num" class:full={isFull(r)}>{r.count}/{r.cap}</span>
        </button>
      {:else}
        <button type="button" class="face none" aria-label="No friend is in a room" data-key="none" aria-expanded={shown === "none"} onpointerenter={() => (pointed = "none")} onclick={() => pin("none")}><Icon name="headphones" size={18} /></button>
      {/each}
      {#if idle.faces.length}<hr />{/if}
      {#each idle.faces as f (f.key)}
        <button type="button" class="face idle" aria-label={f.name} data-key={f.key} aria-expanded={shown === f.key} onpointerenter={() => (pointed = f.key)} onclick={() => pin(f.key)}><FriendFace friend={f} size={36} /></button>
      {/each}
      {#if idle.hidden}
        <button type="button" class="face more num" aria-label={moreLabel(idle.hidden)} title="Show all" aria-expanded="false" onpointerenter={() => (pointed = null)} onclick={() => setExpanded(true)}>+{idle.hidden}</button>
      {/if}
    </div>
    {#if idle.folds && expanded}
      <button type="button" class="less" aria-label="Show less" title="Show less" aria-expanded="true" onpointerenter={() => (pointed = null)} onclick={() => setExpanded(false)}><Icon name="chevron" size={16} /></button>
    {/if}

    {#if card}
      <div bind:this={detail} class="card detail">
        {#if card.kind === "none"}
          <span class="title">No friend is in a room right now</span><span class="muted small">Host one and they can walk in.</span>
        {:else if card.kind === "room"}
          {@const r = card.room}
          {@render title(r)}
          <span class="muted small">{r.count} of {r.cap} in the room</span>
          {#each r.friends as f (f.key)}
            <span class="person">
              <FriendFace friend={f} size={28} />
              <span class="names"><b class="trunc"><bdi>{f.name}</bdi></b>{#if f.handle}<span class="muted small trunc"><bdi>{f.handle}</bdi> on Discord</span>{/if}</span>
            </span>
          {/each}
          {@const way = door(r)}
          {#if way === "link"}
            <span class="muted small">Ask for an invite link to join.</span>
          {:else}
            <button type="button" class="btn" class:btn-primary={way !== "full"} disabled={way === "full"} onclick={() => onjoin(r.key)}>{way === "full" ? "Room is full" : way === "ask" ? "Ask to join" : "Join"}</button>
          {/if}
        {:else}
          {@const f = card.friend}
          <span class="person">
            <FriendFace friend={f} size={40} />
            <span class="names"><b class="trunc"><bdi>{f.name}</bdi></b><span class="muted small">Has AudioMosh open</span></span>
          </span>
          {#if f.handle}<span class="muted small trunc"><bdi>{f.handle}</bdi> on Discord</span>{/if}
        {/if}
      </div>
    {/if}
  </aside>
{/if}

<style>
  /* Against the window's right edge, under the header's buttons. `.lobby` is the positioned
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
  .room:hover, .room[aria-expanded="true"] { background: var(--control-hover); color: var(--text); }
  /* A status color does not read on a control's fill. */
  .room:hover .count, .room[aria-expanded="true"] .count { color: var(--text); }
  .face[aria-expanded="true"], .face:hover { box-shadow: 0 0 0 2px var(--accent); }
  /* The ring sits inside the list's clipped edge. */
  .list :focus-visible { outline-offset: 1px; }
  .none, .more { width: 36px; height: 36px; place-items: center; }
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
  .title { font-weight: 600; font-size: 14px; overflow-wrap: anywhere; }
  .small { font-size: 12px; }
  .title + .small { margin-top: -8px; }
  .person { display: flex; align-items: center; gap: 8px; min-width: 0; }
  .names { display: flex; flex-direction: column; gap: 2px; min-width: 0; font-size: 13px; }
</style>
