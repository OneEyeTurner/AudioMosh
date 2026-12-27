<script lang="ts">
  // Friends list B: a card per room with one large Join, and everyone else as a strip of faces.
  // The buttons do nothing.
  import FriendFace from "./FriendFace.svelte";
  import SignIn from "./SignIn.svelte";
  import type { FriendRoom, FriendsView } from "./friends";

  let { view }: { view: FriendsView } = $props();

  /** "Bix, Cleo and 3 others". */
  function company(r: FriendRoom): string {
    const others = r.count - r.friends.length;
    const names = r.friends.map((f) => f.name);
    if (!others) return names.join(" and ");
    return `${names.join(", ")} and ${others} ${others === 1 ? "other" : "others"}`;
  }
</script>

<aside class="friends" aria-labelledby="mock-friends-title">
  <h2 id="mock-friends-title">Friends</h2>
  {#if view.kind === "signedOut"}
    <div class="room"><SignIn /></div>
  {:else}
    {#each view.rooms as r (r.host)}
      {@const full = r.count >= r.cap}
      {@const others = r.count - r.friends.length}
      <article class="room" aria-label={`${r.host}'s room`}>
        <header>
          <span class="title"><bdi>{r.host}</bdi>'s room</span>
          <span class="chip num" class:space={!full}>{r.count}/{r.cap}</span>
        </header>
        <div class="crowd">
          <span class="stack">
            {#each r.friends.slice(0, 3) as f (f.name)}<FriendFace friend={f} size={36} />{/each}
            {#if others}<span class="more num" aria-hidden="true">+{others}</span>{/if}
          </span>
          <span class="muted small"><bdi>{company(r)}</bdi></span>
        </div>
        <button type="button" class="btn" class:btn-primary={!full} disabled={full}>{full ? "Room is full" : "Join"}</button>
      </article>
    {:else}
      <div class="room quiet">
        <span class="title">No friend is in a room right now</span>
        <span class="muted small">Host one and they can walk in.</span>
      </div>
    {/each}
    {#if view.open.length}
      <section>
        <h3 class="card-title">Has AudioMosh open</h3>
        <ul>
          {#each view.open as f (f.name)}
            <li title={view.live && f.activity ? f.activity : undefined}>
              <FriendFace friend={f} size={36} live={view.live} />
              <span class="small"><bdi>{f.name}</bdi></span>
            </li>
          {/each}
        </ul>
      </section>
    {/if}
  {/if}
</aside>

<style>
  /* Beside the form, against the window's right edge, under the header's buttons. `.shell` is the
     positioned parent. */
  .friends {
    position: absolute; top: 60px; right: 24px; bottom: 40px; width: 280px; overflow: auto;
    display: flex; flex-direction: column; gap: 10px; padding: 8px 0;
  }
  h2 { font-size: 15px; font-weight: 650; margin-bottom: 2px; }
  .room { display: flex; flex-direction: column; gap: 10px; padding: 12px; border-radius: var(--radius); background: var(--row); }
  .room header { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .title { font-weight: 600; font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .space { color: var(--green-text); }
  .crowd { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .small { font-size: 12px; }
  .stack { display: flex; flex: none; }
  .stack > :global(.face + .face) { margin-left: -10px; }
  .more { align-self: center; margin-left: 6px; font-size: 12px; font-weight: 600; color: var(--muted); }
  .quiet { gap: 2px; background: none; border: 1px dashed var(--hairline); }
  section { display: flex; flex-direction: column; gap: 10px; margin-top: 8px; }
  ul { display: grid; grid-template-columns: repeat(4, 1fr); gap: 12px 4px; }
  li { display: flex; flex-direction: column; align-items: center; gap: 4px; min-width: 0; }
  li .small { max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  /* A window too narrow for both: the list goes under the form. */
  @media (max-width: 1040px) {
    .friends { position: static; flex: none; width: min(400px, 100%); margin: 8px auto 24px; overflow: visible; }
    :global(.lobby .mid:has(> .friends)) { flex-direction: column; }
  }
</style>
