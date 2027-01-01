<script lang="ts">
  import type { ModeKind } from "./api";
  import { store } from "./store.svelte";
  import { fmtTurn } from "./util";
  import { MODE_GROUPS, MODE_LABEL, MODE_RULE } from "./modes";
  import { chipSub, letters, ruleSentence, savedRule } from "./turns";
  import { pop } from "./popovers.svelte";
  import Icon from "./Icon.svelte";
  import PopPanel from "./PopPanel.svelte";
  import { AIM } from "./lasers";

  const ICON = { open: "stage", elected: "ballot", roundRobin: "repeat", queue: "list", multi: "users" } as const;
  const mode = $derived(store.view!.mode);
  const isHost = $derived(store.view!.me === store.view!.host);
  const canChange = $derived(store.canChangeMode);
  const locked = $derived(store.view!.modeLocked);
  const setBy = $derived(store.view!.modeBy === store.view!.me ? "you" : store.view!.members.find((m) => m.idx === store.view!.modeBy)?.name);
  const turns = $derived(store.view!.turns);
  // A 0.4.0 host sends no turns: its one length.
  const sub = $derived(mode.kind !== "roundRobin" ? "" : turns ? `· ${chipSub(turns)}` : `· ${fmtTurn(mode.turnMs)}`);
  const why = $derived(turns ? ruleSentence(turns, letters(savedRule(turns), turns.order)) : `${MODE_RULE[mode.kind]}.`);
  const open = $derived(pop.open === "mode");

  let chip: HTMLButtonElement;

  // A lock takes the picker away from under the focus. The chip takes it, so the popover keeps the keyboard.
  function keepFocus(_: HTMLElement) {
    if (document.activeElement === document.body) chip.focus();
  }

  // The switch shows what the room says, not the click.
  function flipLock(e: Event & { currentTarget: HTMLInputElement }) {
    const wanted = e.currentTarget.checked;
    e.currentTarget.checked = locked;
    void store.setModeLock(wanted);
  }

  function pick(kind: ModeKind) {
    pop.close(true);
    void store.setMode(kind);
  }
</script>

{#snippet by()}
  {#if setBy}<p class="who" data-testid="mode-by">Set by <bdi>{setBy}</bdi></p>{/if}
{/snippet}

{#snippet face()}
  <Icon name={ICON[mode.kind]} size={15} /><span class="sr-only">Room mode: </span>{MODE_LABEL[mode.kind]}{#if sub}{" "}<span class="sub">{sub}</span>{/if}
{/snippet}

<span class="modebox" use:pop.box={"mode"} data-aim={AIM.mode}>
  <button bind:this={chip} class="modechip" class:ro={!canChange} data-pop data-testid={canChange ? "mode-chip" : "mode-label"} aria-expanded={open} aria-controls="mode-pop" onclick={() => pop.toggle("mode")}>
    {@render face()}
    {#if !canChange}
      <span class="sr-only" id="mode-why" data-testid="mode-why">Only the host can change the mode</span><span class="glyph"><Icon name="lock" size={13} /></span>
    {:else}
      {#if locked}<span class="glyph" data-testid="mode-lock-mark"><Icon name="lock" size={13} /><span class="sr-only">Only you can change it</span></span>{/if}
      <span class="chev"><Icon name="chevron" size={14} /></span>
    {/if}
  </button>
  {#if open}
    <PopPanel id="mode-pop" label={canChange ? "Room mode" : "Room mode rule"} role="group" width={canChange ? 300 : 280}>
      {#if canChange}
        <div class="menu">
          {#each MODE_GROUPS as g (g.id)}
            <div class="mg" role="group" aria-labelledby={`mgroup-${g.id}`} data-testid={`mode-group-${g.id}`}>
              <div class="mgroup" id={`mgroup-${g.id}`}>{g.label}</div>
              {#each g.modes as kind (kind)}
                <button class="mopt" data-testid={`mode-${kind}`} aria-label={MODE_LABEL[kind]} aria-describedby={`mrule-${kind}`} aria-pressed={mode.kind === kind} onclick={() => pick(kind)}>
                  <span class="mi"><Icon name={ICON[kind]} size={16} /></span>
                  <span class="mname">{MODE_LABEL[kind]}</span>
                  <span class="tick"><Icon name="check" size={14} /></span>
                  <span class="mrule" id={`mrule-${kind}`}>{MODE_RULE[kind]}</span>
                </button>
              {/each}
            </div>
          {/each}
        </div>
        {#if isHost}
          <label class="modelock">
            <span id="mode-lock-name">Only I can change the mode</span>
            <input type="checkbox" role="switch" data-testid="mode-lock" checked={locked} aria-checked={locked} aria-labelledby="mode-lock-name" aria-describedby="mode-lock-hint" onchange={flipLock} />
            <span class="hint" id="mode-lock-hint">{locked ? "No one else can change it." : "Anyone in the room can change it."}</span>
          </label>
        {:else}
          <p class="who foot">Anyone in the room can change the mode.</p>
        {/if}
        {@render by()}
      {:else}
        <p class="why" data-testid="mode-rule" use:keepFocus>{why}</p>
        <p class="who">Only the host can change the mode.</p>
        {@render by()}
      {/if}
    </PopPanel>
  {/if}
</span>

<style>
  .modebox { position: relative; flex: none; }
  .modechip {
    display: inline-flex; align-items: center; gap: 6px; min-height: var(--control-h); padding: 0 9px 0 8px; border-radius: 999px;
    border: 1px solid var(--hairline); background: var(--control); color: var(--text); font-size: 13px; font-weight: 600; white-space: nowrap;
  }
  .modechip :global(svg:first-child) { color: var(--accent-text); flex: none; }
  .modechip .glyph :global(svg) { color: var(--muted); }
  .sub { color: var(--muted); font-weight: 500; }
  .chev { display: inline-grid; color: var(--muted); transition: transform 0.2s; }
  button.modechip:hover { border-color: var(--muted); }
  .modechip[aria-expanded="true"] { border-color: var(--accent); background: var(--live-soft); }
  .modechip[aria-expanded="true"] .chev { transform: rotate(180deg); }
  .modechip.ro { background: transparent; }
  .glyph { display: inline-grid; color: var(--muted); }
  .why { margin: 4px 6px; font-size: 13px; }
  .who { margin: 0 6px 4px; font-size: 12px; color: var(--muted); }
  .modelock, .foot { margin: 6px 0 0; padding: 9px 8px 4px; border-top: 1px solid var(--hairline); }
  .modelock { display: grid; grid-template-columns: 1fr auto; align-items: center; column-gap: 12px; font-size: 13.5px; font-weight: 600; cursor: pointer; }
  .modelock ~ .who, .foot ~ .who { margin: 0 8px 4px; }
  .hint { grid-column: 1; font-size: 12px; font-weight: 400; color: var(--muted); }
  .modelock input { grid-area: 1 / 2 / 3; appearance: none; position: relative; width: 36px; height: 20px; margin: 0; border-radius: 999px; background: var(--border); transition: background 0.15s; cursor: pointer; }
  .modelock input::after { content: ""; position: absolute; top: 2px; left: 2px; width: 16px; height: 16px; border-radius: 50%; background: #fff; transition: transform 0.15s; box-shadow: 0 1px 3px rgba(0, 0, 0, 0.4); }
  .modelock input:checked { background: var(--accent-strong); }
  .modelock input:checked::after { transform: translateX(16px); }
  .menu, .mg { display: flex; flex-direction: column; gap: 1px; }
  .mgroup {
    padding: 10px 8px 6px; margin-top: 4px; border-top: 1px solid var(--hairline);
    font-size: 11px; font-weight: 600; letter-spacing: 0.06em; text-transform: uppercase; color: var(--muted);
  }
  .mg:first-child .mgroup { border-top: 0; margin-top: 0; padding-top: 4px; }
  .mopt {
    display: grid; grid-template-columns: 18px 1fr 16px; align-items: center; column-gap: 9px; width: 100%; padding: 7px 8px;
    border: 0; border-radius: 9px; background: transparent; text-align: left; color: var(--text);
  }
  .mopt:hover { background: var(--surface-2); }
  .mi { color: var(--muted); display: inline-grid; }
  .mname { font-weight: 600; font-size: 13.5px; }
  .tick { color: var(--accent-text); visibility: hidden; display: inline-grid; }
  .mrule { grid-column: 2 / 4; font-size: 12px; color: var(--muted); }
  .mopt[aria-pressed="true"] { background: var(--live-soft); }
  .mopt[aria-pressed="true"] .mi { color: var(--accent-text); }
  .mopt[aria-pressed="true"] .tick { visibility: visible; }
</style>
