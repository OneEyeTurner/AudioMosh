<script lang="ts">
  import { store } from "./store.svelte";
  import { liveInvites } from "./invites";
  import { pop } from "./popovers.svelte";
  import Wordmark from "./Wordmark.svelte";
  import Icon from "./Icon.svelte";
  import SettingsButton from "./SettingsButton.svelte";
  import ModeControl from "./ModeControl.svelte";
  import AudioBar from "./AudioBar.svelte";
  import DiscordWarning from "./DiscordWarning.svelte";
  import { DISCORD_WARNING } from "./discord";
  import CrewButton from "./CrewButton.svelte";

  const isHost = $derived(store.view?.me === store.view?.host);
  const discordWords = $derived(store.discordWarning && DISCORD_WARNING[store.discordWarning]);
  let confirmLeave = $state(false);
  // An expiry passes without a gate event, so the warning looks at the clock too.
  let now = $state(Date.now());
  $effect(() => {
    const t = setInterval(() => (now = Date.now()), 5000);
    return () => clearInterval(t);
  });
  const openLinks = $derived(liveInvites(store.gate, now).filter((i) => !i.approval).length);
  // The warning can wrap the header and move the knock cards under the pointer.
  const warns = $derived(openLinks > 0);
  $effect(() => {
    void warns;
    store.cardsMoved();
  });
  // Below 720 px the audio bar takes a row of its own at the end, so Tab follows the eye.
  const narrowQuery = matchMedia("(max-width: 719px)");
  let narrow = $state(narrowQuery.matches);
  $effect(() => {
    const on = () => (narrow = narrowQuery.matches);
    narrowQuery.addEventListener("change", on);
    return () => narrowQuery.removeEventListener("change", on);
  });
  // A host with someone to take over chooses between handing the room on and ending it.
  function leave() {
    if (store.continuesWith === null) void store.leave();
    else confirmLeave = !confirmLeave;
  }
</script>

<svelte:window onclick={pop.onclick} onkeydown={pop.onkeydown} />

{#snippet audio()}
  <div class="audio"><DiscordWarning describedBy="discord-said" /><AudioBar /></div>
{/snippet}

<header class="header" onfocusout={pop.onfocusout}>
  <Wordmark />
  <ModeControl />
  {#if store.reconnecting}<span class="chip" role="status" data-testid="reconnecting">Reconnecting…</span>{/if}
  {#if discordWords}<span class="sr-only" role="status" id="discord-said" data-testid="discord-said">{discordWords.lead} {discordWords.rest}</span>{/if}
  {#if !narrow}{@render audio()}{/if}
  <CrewButton />
  <button class="btn" data-testid="invite-friends-open" aria-haspopup="dialog" title="Invite friends" onclick={() => (store.inviteFriendsOpen = true)}><Icon name="users" /><span class={isHost ? "wide roomy" : "wide"}>Invite friends</span></button>
  {#if isHost}
    <div class="invite" use:pop.box={"invite"}>
      <button class="btn" data-testid="copy-invite" onclick={() => void store.copyInvite()}><Icon name="link" /><span class="wide">Copy invite link</span></button>
      <button class="btn btn-icon" data-pop data-testid="invite-menu" data-opens="invite" aria-expanded={pop.open === "invite"} aria-controls="invite-menu-list" aria-label="More invite options" onclick={() => pop.toggle("invite")}><Icon name="chevron" /></button>
      {#if pop.open === "invite"}
        <div class="menu card" id="invite-menu-list" data-testid="invite-menu-list">
          <button data-testid="invite-new" onclick={() => { pop.close(true); void store.copyInvite(true); }}>New link</button>
          <button data-testid="invite-panel-open" onclick={() => { pop.close(); store.invitePanel = true; }}>Invite links and settings</button>
        </div>
      {/if}
      {#if openLinks > 0}<span class="chip warn" data-testid="open-links" title="Anyone with one of these links can join without asking">{openLinks === 1 ? "1 link lets anyone in" : `${openLinks} links let anyone in`}</span>{/if}
    </div>
  {/if}
  <label class="out" title={`Output device: ${store.output ?? "System default"}`}>
    <Icon name="speaker" />
    <span class="sr-only">Output device</span>
    <select class="input" data-testid="output-select" value={store.output ?? ""} onchange={(e) => void store.chooseOutput(e.currentTarget.value || null)}>
      <option value="">System default</option>
      {#each store.outputDevices as d (d)}<option value={d}>{d}</option>{/each}
    </select>
  </label>
  <button class="btn btn-danger" data-testid="leave-button" aria-expanded={store.continuesWith === null ? undefined : confirmLeave} disabled={store.leaving} onclick={leave}><Icon name="leave" /><span class="wide">{store.leaving ? "Leaving…" : "Leave"}</span></button>
  <SettingsButton />
  {#if narrow}{@render audio()}{/if}
  {#if confirmLeave && store.continuesWith !== null}
    <div class="confirm" role="group" aria-label="Leave the room" data-testid="leave-confirm">
      <span>The room continues with <bdi>{store.continuesWith}</bdi>.</span>
      <button class="btn btn-sm btn-danger solid" data-testid="leave-hand-on" disabled={store.leaving} onclick={() => { confirmLeave = false; void store.leave(); }}>Leave</button>
      <button class="btn btn-sm btn-danger" data-testid="leave-end" disabled={store.leaving} onclick={() => { confirmLeave = false; void store.leave(true); }}>End for everyone</button>
      <button class="btn btn-sm" onclick={() => (confirmLeave = false)}>Cancel</button>
    </div>
  {/if}
</header>

<style>
  .header {
    position: relative; z-index: 40; display: flex; flex-wrap: wrap; align-items: center; gap: 8px 10px; padding: 8px 14px;
    background: var(--bar); border-bottom: 1px solid transparent;
  }
  .audio { display: flex; align-items: center; gap: 10px; flex: 1 1 200px; max-width: 380px; min-width: 0; margin-left: auto; }
  .invite { position: relative; display: inline-flex; align-items: center; gap: 4px; flex: none; }
  .menu {
    position: absolute; top: calc(100% + 4px); left: 0; z-index: 50; display: flex; flex-direction: column;
    min-width: 220px; padding: 4px; box-shadow: var(--shadow);
  }
  .menu button { text-align: left; padding: 8px 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text); }
  .menu button:hover, .menu button:focus-visible { background: var(--surface-2); }
  .warn { color: var(--amber-text); border-color: var(--amber); background: var(--amber-bg); }
  .out { position: relative; display: inline-grid; place-items: center; width: var(--control-h); height: var(--control-h); flex: none; color: var(--muted); border: 1px solid var(--hairline); border-radius: 10px; background: var(--surface-2); }
  .out:hover { border-color: var(--muted); }
  /* The settings button, as tall as the bar's other controls. */
  .header > :global(.icon-btn) { width: var(--control-h); height: var(--control-h); }
  .out:focus-within { outline: 2px solid var(--focus); outline-offset: 2px; }
  .out select { position: absolute; inset: 0; width: 100%; min-height: 0; padding: 0; opacity: 0; cursor: pointer; }
  .confirm { flex-basis: 100%; display: flex; flex-wrap: wrap; align-items: center; justify-content: flex-end; gap: 8px; font-size: 13px; }
  @media (max-width: 719px) {
    .audio { flex: 1 1 100%; max-width: none; margin-left: 0; }
  }
  /* A host's bar also holds the invite link and its chip: under 1280 px the words would wrap it,
     and your audio gives up width before a control moves to a second row. */
  @media (min-width: 720px) and (max-width: 1279px) {
    .audio { flex-basis: 120px; }
  }
  @media (max-width: 1279px) {
    .roomy { position: absolute; width: 1px; height: 1px; margin: -1px; padding: 0; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; border: 0; }
  }
  @media (max-width: 999px) {
    .wide { position: absolute; width: 1px; height: 1px; margin: -1px; padding: 0; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; border: 0; }
  }
</style>
