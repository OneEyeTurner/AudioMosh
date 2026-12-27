<script lang="ts">
  import { SvelteSet } from "svelte/reactivity";
  import { store } from "./store.svelte";
  import { inRoomLine, type InviteFriendsView } from "./friendInvites";
  import FriendFace from "./FriendFace.svelte";

  let { view }: { view: InviteFriendsView } = $props();

  // Friends pressed here whom the view does not call invited yet.
  const pressed = new SvelteSet<string>();
  $effect(() => {
    for (const f of view.friends) if (f.invited) pressed.delete(f.key);
  });

  async function invite(id: string) {
    pressed.add(id);
    if (!(await store.inviteFriend(id))) pressed.delete(id);
  }
</script>

<section aria-labelledby="invite-friends-title" data-testid="invite-friends">
  <h3 id="invite-friends-title">Invite friends</h3>
  {#if view.friends.length === 0}
    <p class="muted small" data-testid="invite-friends-empty">Friends appear here when they have AudioMosh open. Until then, copy a link for them below.</p>
  {:else}
    {#if view.full}
      <p class="inline-warning" role="note" data-testid="invite-friends-full">Room is full. You can invite a friend when someone leaves.</p>
    {:else}
      <p class="muted small">These friends have AudioMosh open. An invite shows up in their lobby, and they join without a link.</p>
    {/if}
    <ul>
      {#each view.friends as f (f.key)}
        <li data-testid={`invite-friend-${f.key}`}>
          <FriendFace friend={f} />
          <span class="who">
            <b><bdi>{f.name}</bdi></b>
            <span class="muted small trunc"><bdi>{f.handle}</bdi>{f.inRoom === null ? "" : ` · ${inRoomLine(f.inRoom)}`}</span>
          </span>
          {#if f.invited || pressed.has(f.key)}
            <span class="chip" data-testid={`invited-${f.key}`}>Invited</span>
          {:else}
            <button type="button" class="btn btn-sm" data-testid={`invite-friend-btn-${f.key}`} disabled={view.full} title={view.full ? "Room is full" : undefined} aria-label={`Invite ${f.name}`} onclick={() => void invite(f.key)}>Invite</button>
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
  .chip { padding: 3px 10px; }
  .inline-warning { font-size: 12px; }
</style>
