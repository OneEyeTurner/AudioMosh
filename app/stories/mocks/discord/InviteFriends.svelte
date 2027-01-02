<script lang="ts">
  // A mock of inviting friends from inside a room, for the top of the invite panel. Invite marks a
  // friend invited and nothing else happens.
  import { untrack } from "svelte";
  import DiscordFace from "./DiscordFace.svelte";
  import FriendFace from "./FriendFace.svelte";
  import type { InviteView } from "./friends";

  let { view }: { view: InviteView } = $props();

  let invited = $state(untrack(() => view.friends.filter((f) => f.invited).map((f) => f.name as string)));
</script>

<section aria-labelledby="mock-invite-friends">
  <h3 id="mock-invite-friends">Invite friends</h3>
  {#if view.friends.length === 0}
    <p class="muted small">Friends appear here when they have AudioMosh open. Until then, copy a link for them below.</p>
  {:else}
    {#if view.full}
      <p class="inline-warning" role="note">Room is full. You can invite a friend when someone leaves.</p>
    {:else}
      <p class="muted small">These friends have AudioMosh open. An invite shows up in their lobby, and they join without a link.</p>
    {/if}
    <ul>
      {#each view.friends as f (f.name)}
        <li>
          <FriendFace friend={f} />
          <span class="who">
            <b><bdi>{f.name}</bdi></b>
            <span class="muted small discord"><DiscordFace name={f.name} size={14} /><span><bdi>{f.handle}</bdi>{f.inRoom ? ` · In ${f.inRoom}` : ""}</span></span>
          </span>
          {#if invited.includes(f.name)}
            <span class="chip">Invited</span>
          {:else}
            <button type="button" class="btn btn-sm" disabled={view.full} title={view.full ? "Room is full" : undefined} aria-label={`Invite ${f.name}`} onclick={() => invited.push(f.name)}>Invite</button>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  /* As InvitePanel draws its sections and its rows of links. */
  section { display: flex; flex-direction: column; gap: 10px; }
  h3 { margin: 0 0 -2px; font-size: 14px; }
  .small { font-size: 12px; }
  ul { display: flex; flex-direction: column; gap: 6px; }
  li { display: flex; align-items: center; gap: 10px; padding: 6px 10px; border: 1px solid var(--border); border-radius: var(--radius-sm); font-size: 13px; }
  .who { display: flex; flex-direction: column; min-width: 0; flex: 1; }
  .discord { display: flex; align-items: center; gap: 5px; min-width: 0; }
  .discord span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .chip { padding: 3px 10px; }
  .inline-warning { font-size: 12px; }
</style>
