<script lang="ts">
  import type { StartMode } from "./api";
  import { store } from "./store.svelte";
  import { MAX_TURN_SEC, MIN_TURN_SEC, TURN_RULE, turnSec } from "./settings";

  // No Multi: `hostMode` is saved in a format older builds read, and they know four modes.
  const MODES: { kind: StartMode; label: string }[] = [
    { kind: "open", label: "Open" },
    { kind: "elected", label: "Elected" },
    { kind: "roundRobin", label: "Round robin" },
    { kind: "queue", label: "Queue" },
  ];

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
  <label class="setting-label" for="settings-mode">Mode for rooms you host</label>
  <div class="row">
    <select
      id="settings-mode"
      class="input"
      data-testid="settings-mode"
      value={store.settings.hostMode}
      onchange={(e) => void store.saveSettings({ hostMode: e.currentTarget.value as StartMode })}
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

<style>
  .row { display: flex; align-items: center; gap: 10px; }
  .row select { flex: 1; min-width: 0; }
  .turn { display: inline-flex; align-items: center; gap: 6px; flex: none; }
  .turn input { width: 80px; }
</style>
