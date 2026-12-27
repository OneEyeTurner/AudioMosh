<script lang="ts">
  import { onMount } from "svelte";
  import { store } from "./store.svelte";
  import { updater } from "./updater.svelte";
  import Wordmark from "./Wordmark.svelte";
  import SettingsButton from "./SettingsButton.svelte";
  import Avatar from "./Avatar.svelte";
  import LibraryButton from "./LibraryButton.svelte";
  import FavoritesButton from "./FavoritesButton.svelte";
  import FriendsRail from "./FriendsRail.svelte";
  import { clock } from "./invite";
  import { liveFriendInvites } from "./friendInvites";
  import FriendInviteCard from "./FriendInviteCard.svelte";
  import { decode } from "./look";
  import { company } from "./recent";
  import { DEV_HELP, ago, devBuild } from "./update";

  let ticket = $state("");
  // An installing update restarts the app in a moment, which would cut a new room short.
  const installing = $derived(updater.state.phase.kind === "installing");
  const busy = $derived(store.phase === "connecting" || installing);

  onMount(() => void store.refreshDiscord());

  // An invite runs out without a word from Rust, so the cards look at the clock.
  let now = $state(Date.now());
  const friendInvites = $derived(liveFriendInvites(store.friendInvites, now));
  onMount(() => {
    const t = setInterval(() => (now = Date.now()), 5000);
    return () => clearInterval(t);
  });

  function changeAlien() {
    store.settingsAt = "alien";
    store.settingsOpen = true;
  }
</script>

<div class="lobby">
  <header class="top">
    <div class="brand">
      <Wordmark />
      {#if devBuild(updater.version)}<span class="chip dev" data-testid="dev-badge" title={`A dev build of main. ${DEV_HELP}`}>Dev</span>{/if}
    </div>
    <span class="gear"><LibraryButton icon /><FavoritesButton /><SettingsButton /></span>
  </header>
  <div class="mid">
    <form class="pane panel" onsubmit={(e) => { e.preventDefault(); if (!busy) void store.join(ticket); }}>
      <p class="tag muted">Share live computer audio with your friends. Keep talking in Discord.</p>

      <div class="you">
        <!-- The saved alien loads with the settings; until then the button holds its place. -->
        <button type="button" class="alien" data-testid="lobby-alien" aria-label="Change your alien" aria-haspopup="dialog" title="Change your alien" onclick={changeAlien}>
          {#if store.settingsReady}<Avatar look={decode(store.settings.look, store.settings.avatar)} size={44} />{/if}
          <span class="pen" aria-hidden="true">✎</span>
        </button>
        <label class="field">
          <span>Your name</span>
          <input class="input" data-testid="name-input" bind:value={store.name} maxlength="32" autocomplete="off" spellcheck="false" disabled={busy} />
        </label>
      </div>

      <button type="button" class="btn btn-primary big" data-testid="host-button" disabled={busy} onclick={() => void store.host()}>
        {#if store.phase === "connecting" && !store.joining}<span class="spinner"></span> Connecting{:else}Host a room{/if}
      </button>

      <div class="or"><span>or join a friend</span></div>

      {#if store.phase === "connecting" && store.joining}
        <div class="waiting" role="status" data-testid="join-waiting">
          {#if store.knocking}
            <p class="ask">Waiting for the host to let you in</p>
            <p class="small">Your device code <code class="mono" data-testid="own-device">{store.knocking}</code>. The host sees the same code on your request.</p>
          {:else}
            <p><span class="spinner"></span> Connecting to the room</p>
          {/if}
          <div class="row">
            <button type="button" class="btn" data-testid="join-cancel" onclick={() => void store.cancelJoin()}>Cancel</button>
          </div>
        </div>
      {/if}

      {#if store.inbox.pending}
        {@const p = store.inbox.pending}
        {@const o = store.inbox.offered}
        <div class="invite-link" data-testid="invite-link" role="status">
          <p>Invite link opened at {clock(p.atMs)} · host device <code class="mono" data-testid="invite-host">{p.host}</code></p>
          {#if o}
            <p class="ask" data-testid="invite-offered">You opened another invite link. Use it instead?</p>
            <p class="muted small">The new one, opened at {clock(o.atMs)}: host device <code class="mono">{o.host}</code></p>
            <div class="row">
              <button type="button" class="btn" data-testid="invite-use-new" disabled={busy} onclick={() => void store.chooseInvite(o.id)}>Use the new one</button>
              <button type="button" class="btn" data-testid="invite-keep" disabled={busy} onclick={() => void store.chooseInvite(p.id)}>Keep the first</button>
            </div>
          {:else}
            <div class="row">
              <button type="button" class="btn btn-primary" data-testid="invite-join" disabled={busy} onclick={() => void store.joinInvite()}>Join this room</button>
              <button type="button" class="btn" data-testid="invite-forget" disabled={busy} onclick={() => void store.forgetInvite()}>Not now</button>
            </div>
          {/if}
        </div>
      {/if}

      {#each friendInvites as invite (invite.from.key)}
        <FriendInviteCard {invite} {busy} />
      {/each}

      <label class="field">
        <span>Ticket</span>
        <input
          class="input mono"
          type="password"
          data-testid="ticket-input"
          placeholder="Paste an invite link or a ticket (mosh2...)"
          bind:value={ticket}
          autocomplete="off"
          spellcheck="false"
          disabled={busy}
        />
      </label>
      <button class="btn big" data-testid="join-button" disabled={busy || !ticket.trim()}>Join a room</button>

      {#if store.recent.length}
        <div class="or"><span>or go back to a recent room</span></div>
        <ul class="recent" data-testid="recent-rooms">
          {#each store.recent as r (r.room)}
            {@const c = company(r)}
            <li data-testid="recent-room">
              <div class="who">
                <span class="title">{#if r.hostWasMe}Your room{:else}<bdi>{r.host}</bdi>'s room{/if}</span>
                <span class="muted small">
                  {#if c.names.length}with {#each c.names as n, i}<bdi>{n}</bdi>{i < c.names.length - 1 ? ", " : ""}{/each}{#if c.more} and {c.more} more{/if} · {/if}{ago(r.atMs, Date.now())}
                </span>
              </div>
              <button type="button" class="btn" data-testid="recent-rejoin" disabled={busy} onclick={() => void store.rejoin(r.room)}>Rejoin</button>
            </li>
          {/each}
        </ul>
      {/if}

      {#if store.lobbyError}<p class="inline-error" role="alert" data-testid="lobby-error"><bdi>{store.lobbyError}</bdi></p>{/if}
      {#if store.knockAgain && store.phase === "lobby"}<button type="button" class="btn" data-testid="knock-again" onclick={() => void store.knockAgainNow()}>Knock again</button>{/if}
      {#if store.lobbyNotice}<p class="notice" role="status" data-testid="lobby-notice">{store.lobbyNotice}{#if store.lobbyDetail}: <bdi>{store.lobbyDetail}</bdi>{/if}</p>{/if}
    </form>
  </div>
  <FriendsRail view={store.friends} onjoin={(host) => void store.joinFriend(host)} />
  {#if updater.version}<p class="version muted" data-testid="app-version">Version {updater.version}</p>{/if}
</div>

<style>
  .lobby { position: relative; height: 100%; display: flex; flex-direction: column; }
  .top { display: flex; align-items: center; justify-content: space-between; padding: 12px 16px; }
  .top :global(.wordmark) { font-size: 18px; font-weight: 800; }
  /* The form sits in the middle of the page, with no card around it. Its margin centers it while
     it fits, and lets the page scroll once it does not. */
  .mid { flex: 1; min-height: 0; display: flex; overflow: auto; padding: 8px 24px; }
  .panel { width: min(400px, 100%); margin: auto; padding: 8px 0; display: flex; flex-direction: column; gap: 14px; }
  .tag { margin-top: -4px; }
  .field { display: flex; flex-direction: column; gap: 6px; font-weight: 500; font-size: 13px; }
  .you { display: flex; align-items: flex-end; gap: 12px; }
  .you .field { flex: 1; min-width: 0; }
  .alien {
    position: relative; flex: none; width: 48px; height: 48px; padding: 2px; border: 0; border-radius: 50%;
    background: var(--control); color: var(--text);
  }
  .alien:hover { background: var(--control-hover); }
  .pen {
    position: absolute; right: -4px; bottom: -4px; display: grid; place-items: center; width: 20px; height: 20px;
    border-radius: 50%; font-size: 11px; color: #fff; background: var(--accent-strong); box-shadow: 0 0 0 2px var(--bg);
  }
  .big { min-height: 40px; }
  .mono { font-family: var(--mono); }
  .version { padding: 10px 16px; font-size: 12px; text-align: center; }
  .brand { display: flex; align-items: center; gap: 10px; }
  .gear { display: flex; gap: 4px; }
  .dev { color: var(--amber-text); background: var(--amber-bg); }
  .or { display: flex; align-items: center; gap: 12px; color: var(--muted); font-size: 12px; margin: 4px 0; }
  .or::before, .or::after { content: ""; flex: 1; height: 1px; background: var(--hairline); }
  .waiting { display: flex; flex-direction: column; gap: 8px; padding: 12px; border-radius: var(--radius-sm); background: var(--row); font-size: 13px; }
  .waiting p { margin: 0; }
  .waiting .ask { font-weight: 600; }
  .waiting code { white-space: nowrap; }
  .invite-link { display: flex; flex-direction: column; gap: 8px; padding: 12px; border-radius: var(--radius-sm); border: 1px solid var(--accent); font-size: 13px; }
  .invite-link p { margin: 0; }
  .invite-link .ask { font-weight: 600; }
  .invite-link code { white-space: nowrap; }
  .small { font-size: 12px; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .recent { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 8px; }
  .recent li { display: flex; align-items: center; gap: 10px; padding: 8px 12px; border-radius: var(--radius-sm); background: var(--row); }
  .recent .who { display: flex; flex-direction: column; gap: 2px; min-width: 0; flex: 1; }
  .recent .title { font-weight: 600; font-size: 13px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .recent .small { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .notice {
    padding: 8px 12px; border-radius: var(--radius-sm); font-size: 13px;
    border: 1px solid var(--amber); background: var(--amber-bg); color: var(--amber-text);
  }
</style>
