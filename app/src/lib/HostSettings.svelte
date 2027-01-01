<script lang="ts">
  import type { StartMode } from "./api";
  import { store } from "./store.svelte";
  import { LONG_SONG_MINUTES, MAX_TURN_SEC, MIN_EACH, MIN_TURN_SEC, TURN_RULE, turnSec } from "./settings";
  import { DEFAULT_AVATAR, type Avatar as AvatarData } from "./avatar";
  import { fromOld, palette } from "./look";
  import { MAX_BLOCK, atMost, previewRounds, previewText } from "./sequencer";
  import { PRESETS, letterAt, unitNoun } from "./turns";
  import Avatar from "./Avatar.svelte";
  import Icon from "./Icon.svelte";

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

  const PREVIEW_MEMBERS: AvatarData[] = [
    { ...DEFAULT_AVATAR, skin: "lime" },
    { ...DEFAULT_AVATAR, skin: "sky", head: "egg", eyes: "one", top: "antenna" },
    { ...DEFAULT_AVATAR, skin: "orchid", head: "bulb", mouth: "ooh", top: "bare" },
    { ...DEFAULT_AVATAR, skin: "bubblegum", head: "bean", mouth: "grin", top: "roundEars" },
  ];
  const s = $derived(store.settings);
  const rounds = $derived(previewRounds(s.rrPreset, s.rrEach, PREVIEW_MEMBERS.length));
  const unitWord = $derived(unitNoun(s.rrSlot, s.rrEach));
  const showLong = $derived(s.rrSlot === "song" || !s.rrCut);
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
  </div>
  <p class="muted help">These are the defaults. A room's mode chip changes that room only.</p>
</div>

{#if s.hostMode === "roundRobin"}
  <div class="rr" role="group" aria-labelledby="rr-h" data-testid="settings-rr">
    <h5 id="rr-h">Round robin</h5>

    <div class="ctl">
      <span class="lab" id="rr-preset-l">Preset a room starts with</span>
      <span class="ordseg" role="group" aria-labelledby="rr-preset-l">
        {#each PRESETS as p (p.id)}
          <button type="button" data-testid={`settings-rr-${p.id}`} aria-pressed={s.rrPreset === p.id} onclick={() => void store.saveSettings({ rrPreset: p.id })}><b>{p.name}</b><small>{p.caption}</small></button>
        {/each}
      </span>
    </div>

    <div class="ctl inline">
      <span class="lab">Each member plays</span>
      <span class="step" role="group" aria-label="Slots each member plays">
        <button type="button" class="icon-btn" data-testid="settings-rr-each-dec" aria-label="Slots each member plays, one fewer" aria-disabled={s.rrEach <= MIN_EACH} onclick={() => s.rrEach > MIN_EACH && void store.saveSettings({ rrEach: s.rrEach - 1 })}><Icon name="minus" size={14} /></button>
        <output class="num" data-testid="settings-rr-each">×{s.rrEach}</output>
        <button type="button" class="icon-btn" data-testid="settings-rr-each-inc" aria-label="Slots each member plays, one more" aria-disabled={s.rrEach >= MAX_BLOCK} onclick={() => s.rrEach < MAX_BLOCK && void store.saveSettings({ rrEach: s.rrEach + 1 })}><Icon name="plus" size={14} /></button>
      </span>
      <span class="muted">{unitWord} a turn</span>
    </div>

    <div class="ctl">
      <span class="lab" id="rr-slot-l">A slot is</span>
      <span class="lenrow">
        <span class="seg" role="group" aria-labelledby="rr-slot-l">
          <button type="button" data-testid="settings-rr-song" aria-pressed={s.rrSlot === "song"} onclick={() => void store.saveSettings({ rrSlot: "song" })}>One song</button>
          <button type="button" data-testid="settings-rr-time" aria-pressed={s.rrSlot === "time"} onclick={() => void store.saveSettings({ rrSlot: "time" })}>A stretch of time</button>
        </span>
        {#if s.rrSlot === "time"}
          <label class="turn">
            <input
              class="input num"
              type="number"
              min={MIN_TURN_SEC}
              max={MAX_TURN_SEC}
              step="1"
              data-testid="settings-turn"
              aria-label="Slot length in seconds"
              aria-invalid={turnError ? "true" : undefined}
              aria-describedby={turnError ? "settings-turn-error" : undefined}
              bind:value={turn}
              onfocus={() => (typingTurn = true)}
              onblur={() => {
                typingTurn = false;
                if (!turnError) turn = store.settings.turnSec;
              }}
              onchange={saveTurn}
            />
            <span class="muted">s a slot</span>
          </label>
        {/if}
      </span>
      {#if turnError && s.rrSlot === "time"}<p class="field-error" id="settings-turn-error" role="alert">{turnError}</p>{/if}
    </div>

    {#if s.rrSlot === "time"}
      <label class="chk"><input type="checkbox" data-testid="settings-rr-cut" checked={s.rrCut} onchange={(e) => void store.saveSettings({ rrCut: e.currentTarget.checked })} /><span>Cut the song when time is up</span></label>
    {/if}
    {#if showLong}
      <label class="ctl inline">
        <span class="lab">A long song ends after</span>
        <select class="input long" data-testid="settings-rr-long" value={s.rrLongSongMin} onchange={(e) => void store.saveSettings({ rrLongSongMin: +e.currentTarget.value })}>
          {#each LONG_SONG_MINUTES as m (m)}<option value={m}>{m} min</option>{/each}
        </select>
      </label>
    {/if}

    <div class="preview" data-testid="settings-rr-preview">
      <span class="lab">With {PREVIEW_MEMBERS.length} members</span>
      <div role="img" aria-label={`${s.rrPreset === "shuffle" ? "For example, " : ""}Round 1: ${previewText(rounds[0])}. Round 2: ${previewText(rounds[1])}`}>
        {#each rounds as round, r (r)}
          <span class="pr" aria-hidden="true">
            <small>Round {r + 1}</small>
            {#each round as b, i (i)}
              <span class="pill" style:--c={palette(fromOld(PREVIEW_MEMBERS[b.member])).skin}><Avatar look={fromOld(PREVIEW_MEMBERS[b.member])} size={16} seed={b.member} /><b>{letterAt(b.member)}{#if b.slots > 1}<i>×{b.slots}</i>{/if}</b></span>
            {/each}
          </span>
        {/each}
        <span class="mono" aria-hidden="true">{s.rrPreset === "shuffle" ? "e.g. " : ""}{previewText(rounds[0])} · {previewText(rounds[1])}</span>
      </div>
      <p class="muted help">{atMost(s.rrSlot, s.rrEach, s.rrLongSongMin, s.turnSec, s.rrCut)}</p>
    </div>
    <p class="muted help">A Custom sequence belongs to one room, because it names that room's members, so Settings keeps only the preset. Build a Custom one with Sequence in the room's Ready to play.</p>
  </div>
{/if}

<label class="check">
  <input type="checkbox" data-testid="settings-member-invites" checked={s.memberInvites} onchange={(e) => void store.saveSettings({ memberInvites: e.currentTarget.checked })} />
  <span>
    <span class="setting-label">Members' friends can ask to join</span>
    <span class="help">While you host, your members can invite their Discord friends. Each one knocks, and you choose Admit or Deny, unless they are your Discord friend and Friends can walk in is on.</span>
    <span class="help">While it is on, a friend of anyone in the room can learn this device's key, and the key does not expire when the setting is turned off. The key can reveal your network address.</span>
  </span>
</label>

<style>
  .row { display: flex; align-items: center; gap: 10px; }
  .row select { flex: 1; min-width: 0; }
  .help { font-size: 13px; margin-top: 6px; }
  .field-error { font-size: 12.5px; color: var(--red-text); }
  .rr { display: flex; flex-direction: column; gap: 12px; margin-top: 12px; padding: 14px; border: 1px solid var(--border); border-radius: var(--radius-sm); background: var(--bg); }
  .rr h5 { margin: 0; font-size: 14px; font-weight: 600; }
  .rr .help { margin: 0; }
  .rr .input { background: var(--surface); }
  .ctl { display: flex; flex-direction: column; align-items: flex-start; gap: 6px; }
  .ctl.inline { flex-direction: row; align-items: center; gap: 14px; flex-wrap: wrap; }
  .lab { font-weight: 500; font-size: 13px; color: var(--muted); }
  .lenrow { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .turn { display: inline-flex; align-items: center; gap: 6px; flex: none; }
  .turn input { width: 84px; }
  .long { width: auto; min-width: 90px; }
  .chk { display: inline-flex; align-items: center; gap: 8px; cursor: pointer; font-size: 13px; }
  .chk input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 0; }
  /* As PresenceSetting draws its boxes. */
  .check { display: flex; align-items: flex-start; gap: 10px; margin-top: 12px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  .check .help { font-size: 12px; margin: 0; }
  .ordseg { display: grid; grid-template-columns: repeat(3, 1fr); gap: 2px; padding: 3px; background: var(--surface); border: 1px solid var(--border); border-radius: var(--radius-sm); max-width: 360px; }
  .ordseg button { display: flex; flex-direction: column; align-items: center; justify-content: center; min-width: 86px; min-height: 40px; padding: 2px 8px; border: 0; border-radius: 7px; background: transparent; color: var(--muted); line-height: 1.15; }
  .ordseg b { font-size: 13.5px; color: var(--text); }
  .ordseg small { font-size: 10.5px; letter-spacing: 0.06em; }
  .ordseg button[aria-pressed="true"] { background: var(--accent-strong); color: #e9e2ff; }
  .ordseg button[aria-pressed="true"] b { color: #fff; }
  .seg { display: inline-flex; padding: 3px; gap: 2px; background: var(--surface); border: 1px solid var(--border); border-radius: var(--radius-sm); }
  .seg button { min-height: 26px; padding: 0 12px; background: transparent; border: 0; border-radius: 7px; color: var(--muted); font-weight: 500; font-size: 13px; }
  .seg button[aria-pressed="true"] { background: var(--accent-strong); color: #fff; }
  .step { display: inline-flex; align-items: center; gap: 2px; }
  .step output { min-width: 2.4ch; text-align: center; font-weight: 700; }
  .preview { display: flex; flex-direction: column; gap: 4px; }
  .preview > div { display: flex; flex-direction: column; gap: 4px; }
  .pr { display: flex; align-items: center; flex-wrap: wrap; gap: 3px; }
  .pr small { width: 52px; font-size: 11px; color: var(--muted); }
  .pill { display: inline-flex; align-items: center; gap: 3px; padding: 1px 6px 1px 2px; border-radius: 999px; background: color-mix(in srgb, var(--c) 22%, var(--surface-2)); border: 1px solid color-mix(in srgb, var(--c) 60%, transparent); font-size: 11.5px; }
  .pill :global(svg) { border-radius: 50%; }
  .pill b { font-weight: 700; }
  .pill i { font-style: normal; color: var(--muted); font-size: 10.5px; margin-left: 1px; }
  .mono { font-family: var(--mono); font-size: 12px; color: var(--muted); letter-spacing: 0.04em; }
</style>
