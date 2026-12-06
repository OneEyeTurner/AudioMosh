<script lang="ts">
  import type { ModeKind } from "./api";
  import { store } from "./store.svelte";
  import { maskTicket } from "./util";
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
</script>

<header class="header">
  <div class="group">
  <Wordmark />
  <div class="seg" role="group" aria-label="Room mode" aria-describedby={isHost ? undefined : "mode-why"}>
    {#each MODES as m (m.kind)}
      <button data-testid={`mode-${m.kind}`} aria-pressed={mode === m.kind} disabled={!isHost} onclick={() => void store.setMode(m.kind)}>{m.label}</button>
    {/each}
  </div>
  {#if !isHost}<span class="muted" id="mode-why" data-testid="mode-why">The host sets the mode</span>{/if}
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
  <div class="invite">
    <button class="btn" data-testid="invite-button" onclick={() => void store.copyTicket()}>
      <Icon name={store.copied ? "check" : "copy"} />{store.copied ? "Copied" : "Invite"}
    </button>
    <code class="masked" data-testid="ticket-masked" title="Invite ticket (hidden)">{maskTicket(store.ticket)}</code>
  </div>
  <label class="out">
    <Icon name="speaker" />
    <span class="sr-only">Output device</span>
    <select class="input" data-testid="output-select" value={store.output ?? ""} onchange={(e) => void store.chooseOutput(e.currentTarget.value || null)}>
      <option value="">System default</option>
      {#each store.outputDevices as d (d)}<option value={d}>{d}</option>{/each}
    </select>
  </label>
  <button class="btn btn-danger" data-testid="leave-button" disabled={store.leaving} onclick={() => void store.leave()}><Icon name="leave" />{store.leaving ? "Leaving…" : "Leave"}</button>
  <SettingsButton />
  </div>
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
  .invite { display: inline-flex; align-items: center; gap: 8px; }
  .masked { font-family: var(--mono); font-size: 12px; color: var(--muted); }
  .out { display: inline-flex; align-items: center; gap: 6px; color: var(--muted); }
  .out select { width: 150px; min-height: 34px; }
</style>
