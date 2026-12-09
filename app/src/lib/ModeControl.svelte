<script lang="ts">
  import type { ModeKind } from "./api";
  import { store } from "./store.svelte";
  import { fmtTurn } from "./util";
  import { MODES as KINDS, MODE_LABEL, MODE_RULE } from "./modes";
  import { chipSub, letters, ruleSentence, savedRule } from "./turns";
  import { pop } from "./popovers.svelte";
  import Icon from "./Icon.svelte";
  import PopPanel from "./PopPanel.svelte";
  import { AIM } from "./lasers";

  const ICON = { open: "stage", elected: "ballot", roundRobin: "repeat", queue: "list", multi: "users" } as const;
  const MODES = KINDS.map((kind) => ({ kind, label: MODE_LABEL[kind], rule: MODE_RULE[kind] }));
  const mode = $derived(store.view!.mode);
  const isHost = $derived(store.view!.me === store.view!.host);
  const turns = $derived(store.view!.turns);
  // A 0.4.0 host sends no turns: its one length.
  const sub = $derived(mode.kind !== "roundRobin" ? "" : turns ? `· ${chipSub(turns)}` : `· ${fmtTurn(mode.turnMs)}`);
  const why = $derived(turns ? ruleSentence(turns, letters(savedRule(turns), turns.order)) : `${MODE_RULE[mode.kind]}.`);
  const open = $derived(pop.open === "mode");

  function pick(kind: ModeKind) {
    pop.close(true);
    void store.setMode(kind);
  }
</script>

{#snippet face()}
  <Icon name={ICON[mode.kind]} size={15} /><span class="sr-only">Room mode: </span>{MODE_LABEL[mode.kind]}{#if sub}{" "}<span class="sub">{sub}</span>{/if}
{/snippet}

<span class="modebox" use:pop.box={"mode"} data-aim={AIM.mode}>
  {#if isHost}
    <button class="modechip" data-pop data-testid="mode-chip" aria-expanded={open} aria-controls="mode-pop" onclick={() => pop.toggle("mode")}>
      {@render face()}<span class="chev"><Icon name="chevron" size={14} /></span>
    </button>
    {#if open}
      <PopPanel id="mode-pop" label="Room mode" role="group" width={300}>
        <div class="menu">
          {#each MODES as m (m.kind)}
            <button class="mopt" data-testid={`mode-${m.kind}`} aria-label={m.label} aria-describedby={`mrule-${m.kind}`} aria-pressed={mode.kind === m.kind} onclick={() => pick(m.kind)}>
              <span class="mi"><Icon name={ICON[m.kind]} size={16} /></span>
              <span class="mname">{m.label}</span>
              <span class="tick"><Icon name="check" size={14} /></span>
              <span class="mrule" id={`mrule-${m.kind}`}>{m.rule}</span>
            </button>
          {/each}
        </div>
      </PopPanel>
    {/if}
  {:else}
    <button class="modechip ro" data-pop data-testid="mode-label" aria-expanded={open} aria-controls="mode-pop" onclick={() => pop.toggle("mode")}>
      {@render face()}<span class="sr-only" id="mode-why" data-testid="mode-why">The host sets the mode</span><span class="info"><Icon name="info" size={14} /></span>
    </button>
    {#if open}
      <PopPanel id="mode-pop" label="Room mode rule" role="group" width={280}>
        <p class="why" data-testid="mode-rule">{why}</p>
        <p class="who">The host sets the mode.</p>
      </PopPanel>
    {/if}
  {/if}
</span>

<style>
  .modebox { position: relative; flex: none; }
  .modechip {
    display: inline-flex; align-items: center; gap: 6px; min-height: 32px; padding: 0 9px 0 8px; border-radius: 999px;
    border: 1px solid var(--hairline); background: var(--control); color: var(--text); font-size: 13px; font-weight: 600; white-space: nowrap;
  }
  .modechip :global(svg:first-child) { color: var(--accent-text); flex: none; }
  .sub { color: var(--muted); font-weight: 500; }
  .chev { display: inline-grid; color: var(--muted); transition: transform 0.2s; }
  button.modechip:hover { border-color: var(--muted); }
  .modechip[aria-expanded="true"] { border-color: var(--accent); background: var(--live-soft); }
  .modechip[aria-expanded="true"] .chev { transform: rotate(180deg); }
  .modechip.ro { background: transparent; }
  .info { display: inline-grid; color: var(--muted); }
  .why { margin: 4px 6px; font-size: 13px; }
  .who { margin: 0 6px 4px; font-size: 12px; color: var(--muted); }
  .menu { display: flex; flex-direction: column; gap: 1px; }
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
