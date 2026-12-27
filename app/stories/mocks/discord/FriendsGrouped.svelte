<script lang="ts">
  // Friends list A: one column in two groups, a row per room and a row per friend. The buttons do
  // nothing.
  import FriendFace from "./FriendFace.svelte";
  import SignIn from "./SignIn.svelte";
  import type { FriendsView } from "./friends";

  let { view }: { view: FriendsView } = $props();
</script>

<aside class="friends" aria-labelledby="mock-friends-title">
  <h2 id="mock-friends-title">Friends</h2>
  {#if view.kind === "signedOut"}
    <div class="box"><SignIn /></div>
  {:else}
    <section>
      <h3 class="card-title">In a room</h3>
      {#if view.rooms.length}
        <ul>
          {#each view.rooms as r (r.host)}
            <li>
              <!-- No status here: being in a room says more than a dot. -->
              <span class="stack">{#each r.friends.slice(0, 2) as f (f.name)}<FriendFace friend={f} />{/each}</span>
              <span class="who">
                <span class="title"><bdi>{r.host}</bdi>'s room</span>
                <span class="muted small">{#each r.friends as f, i (f.name)}<bdi>{f.name}</bdi>{i < r.friends.length - 1 ? ", " : ""}{/each} · <span class="num">{r.count}/{r.cap}</span></span>
              </span>
              {#if r.count >= r.cap}<span class="chip">Full</span>{:else}<button type="button" class="btn btn-sm btn-primary" aria-label={`Join ${r.host}'s room`}>Join</button>{/if}
            </li>
          {/each}
        </ul>
      {:else}
        <p class="muted small box">No friend is in a room right now. Host one and they can walk in.</p>
      {/if}
    </section>
    {#if view.open.length}
      <section>
        <h3 class="card-title">Has AudioMosh open</h3>
        <ul>
          {#each view.open as f (f.name)}
            <li>
              <FriendFace friend={f} live={view.live} />
              <span class="who">
                <span class="title"><bdi>{f.name}</bdi></span>
                {#if view.live && f.activity}<span class="muted small">{f.activity}</span>{/if}
              </span>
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
    display: flex; flex-direction: column; gap: 16px; padding: 8px 0;
  }
  h2 { font-size: 15px; font-weight: 650; }
  section { display: flex; flex-direction: column; gap: 8px; }
  ul { display: flex; flex-direction: column; gap: 6px; }
  li { display: flex; align-items: center; gap: 10px; min-height: 48px; padding: 6px 10px; border-radius: var(--radius-sm); background: var(--row); }
  .who { display: flex; flex-direction: column; gap: 1px; min-width: 0; flex: 1; }
  .title { font-weight: 600; font-size: 13px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .small { font-size: 12px; }
  .who .small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .stack { display: flex; flex: none; }
  .stack > :global(* + *) { margin-left: -12px; }
  .box { padding: 10px 12px; border-radius: var(--radius-sm); background: var(--row); }

  /* A window too narrow for both: the list goes under the form. */
  @media (max-width: 1040px) {
    .friends { position: static; flex: none; width: min(400px, 100%); margin: 8px auto 24px; overflow: visible; }
    :global(.lobby .mid:has(> .friends)) { flex-direction: column; }
  }
</style>
