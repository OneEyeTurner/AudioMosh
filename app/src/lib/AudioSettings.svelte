<script lang="ts">
  import { onMount } from "svelte";
  import type { ModeKind } from "./api";
  import { store } from "./store.svelte";
  import { vars } from "./actions";
  import { MAX_TURN_SEC, MAX_VOLUME, MIN_TURN_SEC, TURN_RULE, turnSec } from "./settings";

  const MODES: { kind: ModeKind; label: string }[] = [
    { kind: "open", label: "Open" },
    { kind: "elected", label: "Elected" },
    { kind: "roundRobin", label: "Round robin" },
    { kind: "queue", label: "Queue" },
  ];

  onMount(() => void store.refreshOutputs());

  // The slider moves freely and saves when it is let go.
  let volume = $state(store.settings.volume);
  let sliding = false;
  $effect(() => {
    const saved = store.settings.volume;
    if (!sliding) volume = saved;
  });
  function saveVolume() {
    sliding = false;
    if (volume !== store.settings.volume) void store.saveSettings({ volume });
  }

  // A refused length stays in the field with its error until the user fixes it. Another save or
  // another mode puts the saved length back and clears the error, unless the user is typing.
  let turn = $state<number | null>(store.settings.turnSec);
  let turnError = $state("");
  let typingTurn = false;
  $effect(() => {
    const saved = store.settings.turnSec;
    void store.settings.hostMode;
    if (!typingTurn) {
      turn = saved;
      turnError = "";
    }
  });
  function saveTurn() {
    const t = turnSec(turn);
    if (t === null) {
      turnError = TURN_RULE;
      return;
    }
    turnError = "";
    if (t !== store.settings.turnSec) void store.saveSettings({ turnSec: t });
  }

</script>

<div class="setting">
  <label class="setting-label" for="settings-output">Output device</label>
  <select
    id="settings-output"
    class="input"
    data-testid="settings-output"
    value={store.output ?? ""}
    onchange={(e) => void store.chooseOutput(e.currentTarget.value || null)}
  >
    <option value="">System default</option>
    {#each store.outputDevices as d (d)}<option value={d}>{d}</option>{/each}
  </select>
</div>

<div class="setting">
  <label class="setting-label" for="settings-volume">Starting volume</label>
  <div class="row">
    <input
      id="settings-volume"
      class="range"
      type="range"
      min="0"
      max={MAX_VOLUME}
      step="5"
      data-testid="settings-volume"
      aria-describedby="settings-volume-help"
      aria-valuetext={`${volume}%`}
      bind:value={volume}
      use:vars={{ "--fill": `${(volume / MAX_VOLUME) * 100}%` }}
      oninput={() => (sliding = true)}
      onchange={saveVolume}
    />
    <span class="num muted pct" aria-hidden="true">{volume}%</span>
  </div>
  <p class="help" id="settings-volume-help">Where each stream's volume starts. A stream you set yourself keeps its own.</p>
</div>

<div class="setting">
  <label class="setting-label" for="settings-mode">Mode for rooms you host</label>
  <div class="row">
    <select
      id="settings-mode"
      class="input"
      data-testid="settings-mode"
      value={store.settings.hostMode}
      onchange={(e) => void store.saveSettings({ hostMode: e.currentTarget.value as ModeKind })}
    >
      {#each MODES as m (m.kind)}<option value={m.kind}>{m.label}</option>{/each}
    </select>
    {#if store.settings.hostMode === "roundRobin"}
      <label class="turn">
        <span class="muted">Turn</span>
        <input
          class="input num"
          type="number"
          min={MIN_TURN_SEC}
          max={MAX_TURN_SEC}
          step="1"
          data-testid="settings-turn"
          aria-label="Turn length in seconds"
          aria-invalid={turnError ? "true" : undefined}
          aria-describedby={turnError ? "settings-turn-error" : undefined}
          bind:value={turn}
          onfocus={() => (typingTurn = true)}
          onblur={() => {
            // A save that failed while the field had focus leaves the saved length to show.
            typingTurn = false;
            if (!turnError) turn = store.settings.turnSec;
          }}
          onchange={saveTurn}
        />
        <span class="muted">s</span>
      </label>
    {/if}
  </div>
  {#if turnError && store.settings.hostMode === "roundRobin"}<p class="field-error" id="settings-turn-error" role="alert">{turnError}</p>{/if}
</div>

<label class="check">
  <input
    type="checkbox"
    data-testid="settings-remember-share"
    checked={store.settings.rememberShare}
    onchange={(e) => void store.saveSettings({ rememberShare: e.currentTarget.checked })}
  />
  <span>
    <span class="setting-label">Remember the apps I share</span>
    <span class="help">Share ticks them again next time, if they are playing.</span>
  </span>
</label>

<label class="check">
  <input
    type="checkbox"
    data-testid="settings-room-control"
    checked={store.settings.roomControl}
    onchange={(e) => void store.saveSettings({ roomControl: e.currentTarget.checked })}
  />
  <span>
    <span class="setting-label">Let the room control my player</span>
    <span class="help">While a player you share is on stage, everyone in the room can press Previous, Play/Pause and Next on it. The host and you always can. A change applies to your live shares at once.</span>
  </span>
</label>

<style>
  .row { display: flex; align-items: center; gap: 10px; }
  .row select { flex: 1; min-width: 0; }
  .pct { width: 5ch; text-align: right; font-size: 12px; }
  .turn { display: inline-flex; align-items: center; gap: 6px; flex: none; }
  .turn input { width: 80px; }
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  .check + .check { margin-top: 12px; }
</style>
