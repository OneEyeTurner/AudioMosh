<script lang="ts">
  import { store } from "./store.svelte";
  import { updater } from "./updater.svelte";
  import Wordmark from "./Wordmark.svelte";
  import SettingsButton from "./SettingsButton.svelte";

  let ticket = $state("");
  // An installing update restarts the app in a moment, which would cut a new room short.
  const installing = $derived(updater.state.phase.kind === "installing");
  const busy = $derived(store.phase === "connecting" || installing);
</script>

<div class="lobby">
  <form class="card panel" onsubmit={(e) => { e.preventDefault(); if (!busy) void store.join(ticket); }}>
    <div class="brand">
      <Wordmark large />
      {#if updater.channel === "dev"}<span class="chip dev" data-testid="dev-badge" title="AudioMosh Dev follows main. It joins rooms only with other dev builds.">Dev</span>{/if}
      <span class="gear"><SettingsButton /></span>
    </div>
    <p class="tag muted">Share live computer audio with your friends. Keep talking in Discord.</p>

    <label class="field">
      <span>Your name</span>
      <input class="input" data-testid="name-input" bind:value={store.name} maxlength="32" autocomplete="off" spellcheck="false" disabled={busy} />
    </label>

    <button type="button" class="btn btn-primary big" data-testid="host-button" disabled={busy} onclick={() => void store.host()}>
      {#if store.phase === "connecting"}<span class="spinner"></span> Connecting{:else}Host a room{/if}
    </button>

    <div class="or"><span>or join a friend</span></div>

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

    {#if store.lobbyError}<p class="inline-error" role="alert" data-testid="lobby-error"><bdi>{store.lobbyError}</bdi></p>{/if}
    {#if store.lobbyNotice}<p class="notice" role="status" data-testid="lobby-notice">{store.lobbyNotice}{#if store.lobbyDetail}: <bdi>{store.lobbyDetail}</bdi>{/if}</p>{/if}
    {#if updater.version}<p class="version muted" data-testid="app-version">Version {updater.version}</p>{/if}
  </form>
</div>

<style>
  .lobby {
    height: 100%; display: grid; place-items: center; padding: 24px; overflow: auto;
    background:
      radial-gradient(600px 400px at 15% 10%, var(--glow), transparent 70%),
      radial-gradient(600px 400px at 90% 95%, rgba(34, 211, 238, 0.12), transparent 70%);
  }
  .panel { width: min(400px, 100%); padding: 28px; display: flex; flex-direction: column; gap: 14px; box-shadow: var(--shadow); }
  .tag { margin-top: -4px; }
  .field { display: flex; flex-direction: column; gap: 6px; font-weight: 500; font-size: 13px; }
  .big { min-height: 40px; }
  .mono { font-family: var(--mono); }
  .version { font-size: 12px; text-align: center; }
  .brand { display: flex; align-items: center; gap: 10px; }
  .gear { margin-left: auto; }
  .dev { color: var(--amber-text); border-color: var(--amber); background: var(--amber-bg); }
  .or { display: flex; align-items: center; gap: 12px; color: var(--muted); font-size: 12px; margin: 4px 0; }
  .or::before, .or::after { content: ""; flex: 1; height: 1px; background: var(--border); }
  .notice {
    padding: 8px 12px; border-radius: var(--radius-sm); font-size: 13px;
    border: 1px solid var(--amber); background: var(--amber-bg); color: var(--amber-text);
  }
</style>
