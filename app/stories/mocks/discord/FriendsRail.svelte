<script lang="ts">
  // A mock of a friends list for the lobby. A friend with an alien uses AudioMosh; one with a
  // Discord picture does not. The buttons do nothing.
  import Avatar from "../../../src/lib/Avatar.svelte";
  import { decode } from "../../../src/lib/look";
  import { avatar, look } from "../../fixtures/room";
  import DiscordFace from "./DiscordFace.svelte";
  import type { Friend, FriendsView, Status } from "./friends";

  let { view }: { view: FriendsView } = $props();

  const STATUS: Record<Status, string> = { online: "Online", idle: "Idle", dnd: "Do not disturb" };
</script>

{#snippet face(f: Friend, live: boolean)}
  <span class="face">
    {#if f.alien === null}<DiscordFace name={f.name} />{:else}<Avatar look={decode(look(f.alien), avatar(f.alien))} size={32} seed={f.alien} />{/if}
    {#if live}<span class="status {f.status}" title={STATUS[f.status]}><span class="sr-only">{STATUS[f.status]}</span></span>{/if}
  </span>
{/snippet}

{#snippet person(f: Friend, live: boolean)}
  <li>
    {@render face(f, live)}
    <span class="who">
      <span class="title"><bdi>{f.name}</bdi></span>
      {#if live && f.activity}<span class="muted small">{f.activity}</span>{/if}
    </span>
  </li>
{/snippet}

<aside class="friends-rail" aria-labelledby="mock-friends-title">
  <h2 id="mock-friends-title">Friends</h2>
  {#if view.kind === "signedOut"}
    <div class="prompt">
      <p>Sign in with Discord to see which friends are in a room, and join them without a link.</p>
      <div><button type="button" class="btn btn-sm discord">Sign in with Discord</button></div>
    </div>
  {:else}
    <section>
      <h3 class="card-title">In a room</h3>
      {#if view.rooms.length}
        <ul>
          {#each view.rooms as r (r.host)}
            {@const full = r.count >= r.cap}
            <li>
              <!-- No status here: being in a room says more than a dot. -->
              <span class="stack">{#each r.friends.slice(0, 2) as f (f.name)}{@render face(f, false)}{/each}</span>
              <span class="who">
                <span class="title"><bdi>{r.host}</bdi>'s room</span>
                <span class="muted small">{#each r.friends as f, i (f.name)}<bdi>{f.name}</bdi>{i < r.friends.length - 1 ? ", " : ""}{/each} · <span class="num">{r.count}/{r.cap}</span></span>
              </span>
              {#if full}<span class="chip">Full</span>{:else}<button type="button" class="btn btn-sm btn-primary" aria-label={`Join ${r.host}'s room`}>Join</button>{/if}
            </li>
          {/each}
        </ul>
      {:else}
        <p class="muted small empty">No friend is in a room right now. Host one and they can walk in.</p>
      {/if}
    </section>
    {#if view.open.length}
      <section>
        <h3 class="card-title">Has AudioMosh open</h3>
        <ul>{#each view.open as f (f.name)}{@render person(f, view.live)}{/each}</ul>
      </section>
    {/if}
    {#if view.onDiscord.length}
      <section>
        <h3 class="card-title">On Discord</h3>
        <ul>{#each view.onDiscord as f (f.name)}{@render person(f, view.live)}{/each}</ul>
        {#if !view.live}<p class="muted small">To see who is online, turn on live status in Settings, Discord.</p>{/if}
      </section>
    {/if}
  {/if}
</aside>

<style>
  /* Beside the form, against the window's right edge, under the header's buttons. `.shell` is the
     positioned parent. */
  .friends-rail {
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
  .face { position: relative; flex: none; display: grid; }
  .stack { display: flex; flex: none; }
  .stack .face + .face { margin-left: -12px; }
  .status { position: absolute; right: -2px; bottom: -2px; width: 11px; height: 11px; border-radius: 50%; box-shadow: 0 0 0 2px var(--bg); }
  .status.online { background: var(--green); }
  .status.idle { background: var(--amber); }
  .status.dnd { background: var(--red); }
  .empty, .prompt { padding: 10px 12px; border-radius: var(--radius-sm); background: var(--row); }
  .prompt { display: flex; flex-direction: column; gap: 10px; font-size: 13px; }
  .discord { background: #5865f2; color: #fff; }
  .discord:hover { background: #5865f2; filter: brightness(1.1); }

  /* A window too narrow for both: the list goes under the form. */
  @media (max-width: 1040px) {
    .friends-rail { position: static; flex: none; width: min(400px, 100%); margin: 8px auto 24px; overflow: visible; }
    :global(.lobby .mid:has(> .friends-rail)) { flex-direction: column; }
  }
</style>
