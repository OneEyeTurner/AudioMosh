<script lang="ts">
  import type { ModeKind } from "./api";
  import { store } from "./store.svelte";
  import { liveInvites } from "./invites";
  import Wordmark from "./Wordmark.svelte";
  import Icon from "./Icon.svelte";
  import SettingsButton from "./SettingsButton.svelte";

  const MODES: { kind: ModeKind; label: string }[] = [
    { kind: "open", label: "Open" },
    { kind: "elected", label: "Elected" },
    { kind: "roundRobin", label: "Round robin" },
    { kind: "queue", label: "Queue" },
  ];
  const mode = $derived(store.view?.mode.kind);
  const isHost = $derived(store.view?.me === store.view?.host);
  let confirmLeave = $state(false);
  let menu = $state(false);
  let menuBox = $state<HTMLElement>();
  let menuButton = $state<HTMLButtonElement>();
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
  function closeMenu(focusButton: boolean) {
    menu = false;
    if (focusButton) menuButton?.focus();
  }
  // A host with someone to take over chooses between handing the room on and ending it.
  function leave() {
    if (store.continuesWith === null) void store.leave();
    else confirmLeave = !confirmLeave;
  }
</script>

<svelte:window
  onclick={(e) => { if (menu && menuBox && !menuBox.contains(e.target as Node)) menu = false; }}
  onkeydown={(e) => { if (menu && e.key === "Escape") closeMenu(true); }}
/>

<header class="header">
  <div class="group">
  <Wordmark />
  <div class="seg" role="group" aria-label="Room mode" aria-describedby={isHost ? undefined : "mode-why"}>
    {#each MODES as m (m.kind)}
      <button data-testid={`mode-${m.kind}`} aria-pressed={mode === m.kind} disabled={!isHost} onclick={() => void store.setMode(m.kind)}>{m.label}</button>
    {/each}
  </div>
  {#if !isHost}<span class="muted" id="mode-why" data-testid="mode-why">The host sets the mode</span>{/if}
  {#if store.reconnecting}<span class="chip" role="status" data-testid="reconnecting">Reconnecting…</span>{/if}
  {#if mode === "roundRobin" && isHost}
    <label class="turn">
      <span class="muted">Turn</span>
      <input
        class="input num"
        type="number"
        min="10"
        max="3600"
        step="1"
        data-testid="turn-input"
        aria-label="Turn length in seconds"
        bind:value={store.turnSec}
        onfocus={() => (store.editingTurn = true)}
        onblur={() => (store.editingTurn = false)}
        onchange={(e) => store.commitTurn(e.currentTarget.valueAsNumber)}
      />
      <span class="muted">s</span>
    </label>
  {/if}
  </div>
  <div class="group right">
  {#if isHost}
  <div class="invite" bind:this={menuBox}>
    <button class="btn" data-testid="copy-invite" onclick={() => void store.copyInvite()}><Icon name="link" />Copy invite link</button>
    <button class="btn btn-icon" data-testid="invite-menu" aria-expanded={menu} aria-controls="invite-menu-list" aria-label="More invite options" bind:this={menuButton} onclick={() => (menu = !menu)}><Icon name="chevron" /></button>
    {#if menu}
      <div class="menu card" id="invite-menu-list" data-testid="invite-menu-list">
        <button data-testid="invite-new" onclick={() => { closeMenu(true); void store.copyInvite(true); }}>New link</button>
        <button data-testid="invite-panel-open" onclick={() => { closeMenu(false); store.invitePanel = true; }}>Invite links and settings</button>
      </div>
    {/if}
    {#if openLinks > 0}<span class="chip warn" data-testid="open-links" title="Anyone with one of these links can join without asking">{openLinks === 1 ? "1 link lets anyone in" : `${openLinks} links let anyone in`}</span>{/if}
  </div>
  {/if}
  <label class="out">
    <Icon name="speaker" />
    <span class="sr-only">Output device</span>
    <select class="input" data-testid="output-select" value={store.output ?? ""} onchange={(e) => void store.chooseOutput(e.currentTarget.value || null)}>
      <option value="">System default</option>
      {#each store.outputDevices as d (d)}<option value={d}>{d}</option>{/each}
    </select>
  </label>
  <button class="btn btn-danger" data-testid="leave-button" aria-expanded={store.continuesWith === null ? undefined : confirmLeave} disabled={store.leaving} onclick={leave}><Icon name="leave" />{store.leaving ? "Leaving…" : "Leave"}</button>
  <SettingsButton />
  </div>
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
    display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 10px 16px;
    background: var(--surface); border-bottom: 1px solid var(--border);
  }
  .group { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; }
  .right { margin-left: auto; }
  .turn { display: inline-flex; align-items: center; gap: 6px; }
  .turn input { width: 72px; min-height: 32px; }
  .invite { position: relative; display: inline-flex; align-items: center; gap: 4px; }
  .menu {
    position: absolute; top: calc(100% + 4px); left: 0; z-index: 20; display: flex; flex-direction: column;
    min-width: 220px; padding: 4px; box-shadow: var(--shadow);
  }
  .menu button { text-align: left; padding: 8px 10px; border: 0; border-radius: 6px; background: transparent; color: var(--text); }
  .menu button:hover, .menu button:focus-visible { background: var(--surface-2); }
  .warn { color: var(--amber-text); border-color: var(--amber); background: var(--amber-bg); }
  .out { display: inline-flex; align-items: center; gap: 6px; color: var(--muted); }
  .out select { width: 150px; min-height: 34px; }
  .confirm { flex-basis: 100%; display: flex; flex-wrap: wrap; align-items: center; justify-content: flex-end; gap: 8px; font-size: 13px; }
</style>
