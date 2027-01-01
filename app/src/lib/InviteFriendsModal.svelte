<script lang="ts">
  import { onMount, tick } from "svelte";
  import { SvelteSet } from "svelte/reactivity";
  import { store } from "./store.svelte";
  import { BLOCKED_NOTE, ROWS_SHOWN, countLine, foldRows, moreRowsLabel, search, whereLine, type InviteFriendsView } from "./friendInvites";
  import { trapTab } from "./dialog";
  import FriendFace from "./FriendFace.svelte";
  import Icon from "./Icon.svelte";
  import MyMenuAlien from "./MyMenuAlien.svelte";
  import Toasts from "./Toasts.svelte";

  /** Null until Rust first says who is there. */
  let { view }: { view: InviteFriendsView | null } = $props();

  let dlg: HTMLDialogElement;
  let box = $state<HTMLInputElement>();
  let query = $state("");

  const signedOut = $derived(view?.kind === "signedOut");
  const list = $derived(view?.kind === "friends" ? view : null);
  const looking = $derived(view === null || !!list?.looking);
  const full = $derived(list?.blocked === "full");
  // A member the host has not let invite has no link to copy either.
  const noLink = $derived(list?.blocked === "host");
  const online = $derived(search(list?.online ?? [], query));
  const offline = $derived(search(list?.offline ?? [], query));
  const searching = $derived(query.trim() !== "");
  const nobody = $derived(!!list && !list.online.length && !list.offline.length);

  let expanded = $state({ online: false, offline: false });
  const onlineRows = $derived(foldRows(online, expanded.online));
  const offlineRows = $derived(foldRows(offline, expanded.offline));

  // Friends pressed here whom the view does not call invited yet.
  const pressed = new SvelteSet<string>();
  $effect(() => {
    for (const f of list?.online ?? []) if (f.offer === "invited") pressed.delete(f.key);
  });

  // The box can show after the dialog opened, as a sign-in ends.
  $effect(() => {
    if (box && dlg.open) box.focus();
  });

  onMount(() => {
    dlg.showModal();
    (box ?? dlg.querySelector<HTMLElement>('[data-testid="invite-friends-sign-in"]'))?.focus();
    store.askFriends(true);
    return () => store.askFriends(false);
  });

  async function invite(key: string) {
    pressed.add(key);
    // The pressed button is gone, so the focus goes to what replaced it.
    await tick();
    dlg.querySelector<HTMLElement>(`[data-testid="invited-${key}"]`)?.focus();
    if (!(await store.inviteFriend(key))) pressed.delete(key);
  }

  async function showAll(section: "online" | "offline") {
    expanded[section] = true;
    await tick();
    // The pressed button is gone. Focus goes to the first button it revealed.
    const rows = [...dlg.querySelectorAll<HTMLElement>(`[data-section="${section}"] li`)].slice(ROWS_SHOWN);
    const next = rows.map((r) => r.querySelector<HTMLButtonElement>("button:not(:disabled)")).find((b) => b);
    (next ?? box)?.focus();
  }
</script>

{#snippet copy(key: string, name: string)}
  <button type="button" class="btn btn-sm" data-testid={`invite-copy-${key}`} disabled={noLink} aria-label={`Copy a link for ${name}`} onclick={() => void store.copyFriendLink()}>Copy link</button>
{/snippet}

<dialog bind:this={dlg} class="sheet card" data-testid="invite-friends-modal" aria-labelledby="invite-friends-title" onclose={() => (store.inviteFriendsOpen = false)} onkeydown={(e) => trapTab(dlg, e)}>
  <div class="body">
    <header>
      <h2 id="invite-friends-title">Invite friends</h2>
      <button type="button" class="btn btn-icon" data-testid="invite-friends-close" aria-label="Close" onclick={() => dlg.close()}><Icon name="close" /></button>
    </header>

    {#if signedOut}
      <div class="signed-out" data-testid="invite-friends-signed-out">
        <p>Sign in with Discord to see which friends have AudioMosh open.</p>
        {#if store.discordAccount.kind === "signingIn"}
          <p class="muted small" role="status">Waiting for Discord in your browser…</p>
          <button type="button" class="btn btn-sm" onclick={() => void store.cancelDiscordSignIn()}>Cancel</button>
        {:else}
          <button type="button" class="btn discord" data-testid="invite-friends-sign-in" onclick={() => void store.signInDiscord()}>Sign in with Discord</button>
        {/if}
        {#if store.discordError}<p class="inline-error" role="alert"><bdi>{store.discordError}</bdi></p>{/if}
      </div>
    {:else}
      <input bind:this={box} class="input" type="search" data-testid="invite-friends-search" aria-label="Search friends" placeholder="Search friends" autocomplete="off" spellcheck="false" bind:value={query} />
      <p class="sr-only" role="status" aria-live="polite">{searching && list ? countLine(online.length + offline.length) : ""}</p>

      {#if list?.blocked}
        <p class="inline-warning" role="note" data-testid={`invite-friends-${list.blocked}`}><Icon name="warning" size={14} /><span>{BLOCKED_NOTE[list.blocked]}</span></p>
      {/if}

      {#if searching && !online.length && !offline.length}
        <p class="muted small" data-testid="invite-friends-no-match">No friend matches your search.</p>
      {:else if nobody && !looking}
        <p class="muted small" data-testid="invite-friends-empty">No friends to list yet. Copy a link to invite someone.</p>
      {:else}
        {#if online.length || !searching}
          <section aria-labelledby="invite-online-title" data-section="online">
            <h3 id="invite-online-title">Online</h3>
            {#if !online.length}
              <p class="muted small" role="status" data-testid={looking ? "invite-friends-looking" : "invite-friends-none-online"}>{looking ? "Looking for friends…" : "No friends have AudioMosh open right now."}</p>
            {/if}
            <ul>
              {#each onlineRows.shown as f (f.key)}
                <li data-testid={`invite-friend-${f.key}`}>
                  <FriendFace friend={f} />
                  <span class="who">
                    <b class="trunc"><bdi>{f.name}</bdi></b>
                    <span class="muted small trunc"><bdi>{f.handle}</bdi>{f.handle ? " · " : ""}{whereLine(f.where)}</span>
                  </span>
                  {#if f.offer === "update"}
                    <span class="update"><span class="muted small">Needs an update</span>{@render copy(f.key, f.name)}</span>
                  {:else if f.offer === "invited" || pressed.has(f.key)}
                    <span class="chip" tabindex="-1" data-testid={`invited-${f.key}`}>Invited</span>
                  {:else}
                    <button type="button" class="btn btn-sm" data-testid={`invite-friend-btn-${f.key}`} disabled={!!list?.blocked} aria-label={`Invite ${f.name}`} onclick={() => void invite(f.key)}>Invite</button>
                  {/if}
                </li>
              {/each}
            </ul>
            {#if onlineRows.hidden}
              <button type="button" class="btn btn-sm more" data-testid="invite-friends-more-online" aria-label={`Show ${onlineRows.hidden} more online friends`} onclick={() => void showAll("online")}>{moreRowsLabel(onlineRows.hidden)}</button>
            {/if}
          </section>
        {/if}
        {#if offline.length}
          <section aria-labelledby="invite-offline-title" data-section="offline">
            <h3 id="invite-offline-title">Not online</h3>
            <ul>
              {#each offlineRows.shown as f (f.key)}
                <li data-testid={`invite-friend-${f.key}`}>
                  <FriendFace friend={f} />
                  <span class="who">
                    <b class="trunc"><bdi>{f.name}</bdi></b>
                    <span class="muted small trunc"><bdi>{f.handle}</bdi></span>
                  </span>
                  {@render copy(f.key, f.name)}
                </li>
              {/each}
            </ul>
            {#if offlineRows.hidden}
              <button type="button" class="btn btn-sm more" data-testid="invite-friends-more-offline" aria-label={`Show ${offlineRows.hidden} more friends who are not online`} onclick={() => void showAll("offline")}>{moreRowsLabel(offlineRows.hidden)}</button>
            {/if}
          </section>
        {/if}
      {/if}
    {/if}

    <footer>
      <span class="muted small">For anyone not listed</span>
      <button type="button" class="btn btn-sm" data-testid="invite-friends-copy" disabled={noLink} aria-label="Copy a link for anyone not listed" onclick={() => void store.copyFriendLink()}><Icon name="copy" size={14} />Copy link</button>
    </footer>
  </div>
  <MyMenuAlien />
  <Toasts />
</dialog>

<style>
  /* As InvitePanel draws its sheet. */
  .sheet {
    width: min(520px, calc(100vw - 32px)); max-height: calc(100vh - 32px); padding: 0; margin: auto;
    color: var(--text); box-shadow: var(--shadow); overflow: auto;
  }
  .sheet::backdrop { background: rgba(5, 6, 10, 0.6); backdrop-filter: blur(3px); }
  .body { display: flex; flex-direction: column; gap: 16px; padding: 18px; }
  header, footer { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
  footer { padding-top: 12px; border-top: 1px solid var(--border); }
  h2 { margin: 0; font-size: 17px; }
  h3 { margin: 0; font-size: 14px; }
  section { display: flex; flex-direction: column; gap: 8px; }
  .input { flex: none; }
  .small { font-size: 12px; }
  ul { display: flex; flex-direction: column; gap: 6px; }
  ul:empty { display: none; }
  li { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 10px; padding: 6px 10px; border: 1px solid var(--border); border-radius: var(--radius-sm); font-size: 13px; }
  .who { display: flex; flex-direction: column; min-width: 0; flex: 1 1 140px; }
  /* In a narrow window the words and their button take a line of their own, not the name's room. */
  .update { display: flex; align-items: center; gap: 10px; margin-left: auto; }
  .chip { padding: 3px 10px; }
  .more { align-self: center; }
  .inline-warning { font-size: 12px; }
  .signed-out { display: flex; flex-direction: column; align-items: flex-start; gap: 10px; }
  /* As DiscordAccount draws its sign-in button. */
  .discord { background: #5865f2; color: #fff; }
  .discord:hover:not(:disabled) { background: #4752c4; }
</style>
