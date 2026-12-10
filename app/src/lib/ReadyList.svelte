<script lang="ts">
  import { onDestroy, tick, untrack } from "svelte";
  import { store } from "./store.svelte";
  import { fmtTurn, findMember, keyOf, sameKey } from "./util";
  import { MODE_LABEL } from "./modes";
  import { readyRows, splitWaiting, wonWords, type Row } from "./ready";
  import { AIM } from "./lasers";
  import { roundSummary, slotsOf, MARK_PATH } from "./turns";
  import { turnLeft } from "./turnclock.svelte";
  import SourceRow from "./SourceRow.svelte";
  import SourcePuck from "./SourcePuck.svelte";
  import { startsFolded } from "./puck";
  import { listFold } from "./listfold.svelte";
  import { land, win } from "./win.svelte";
  import WaitingCard from "./WaitingCard.svelte";
  import TurnSlots from "./TurnSlots.svelte";
  import TurnStatus from "./TurnStatus.svelte";
  import Icon from "./Icon.svelte";
  import Avatar from "./Avatar.svelte";
  import { decode } from "./look";

  const v = $derived(store.view!);
  const mode = $derived(v.mode);
  const count = turnLeft(() => v.turns);
  const rows = $derived(readyRows(v, count.left));
  const split = $derived(splitWaiting(rows, mode.kind, v.queue.length));
  const isHost = $derived(v.me === v.host);
  // A 0.4.0 host sends no turns: the old line stays.
  const turns = $derived(v.turns);
  const onStage = $derived(turns && turns.onStage !== null ? turns.onStage : null);
  const at = $derived(turns && onStage !== null ? turns.at : null);
  const nowName = $derived(onStage === null ? null : (findMember(v, onStage)?.name ?? null));
  const nextName = $derived(turns?.nextKey ? (findMember(v, turns.nextKey.member)?.name ?? null) : null);
  const summary = $derived(turns ? roundSummary(turns.round, slotsOf(turns.now, at), nowName, nextName) : "");
  const canPass = $derived(onStage !== null && (isHost || onStage === v.me));
  const passName = $derived(onStage === v.me ? "Pass: your turn ends now" : `Pass: ${nowName}'s turn ends now`);
  let heading = $state<HTMLElement>();

  // Below 720 px the list starts folded to pucks, decided once as it opens. The member's own choice holds after.
  const opensFolded = startsFolded(window.innerWidth);
  const folded = $derived(rows.length > 0 && (listFold.choice ?? opensFolded));
  let marked = $state<string | null>(null);
  let markTimer: ReturnType<typeof setTimeout> | undefined;
  let foldBtn = $state<HTMLButtonElement>();

  // A puck unfolds the list and marks its row: scrolled into view, outlined for a moment, and holding the focus.
  async function show(row: Row | null) {
    listFold.choice = false;
    await tick();
    if (!row) return foldBtn?.focus();
    const el = document.querySelector<HTMLElement>(`[data-testid="source-${row.member}-${row.source}"]`);
    if (!el) return foldBtn?.focus();
    el.scrollIntoView({ block: "nearest", inline: "nearest" });
    el.focus({ preventScroll: true });
    marked = `${row.member}:${row.source}`;
    clearTimeout(markTimer);
    markTimer = setTimeout(() => (marked = null), 1400);
  }
  onDestroy(() => clearTimeout(markTimer));

  const soloStageId = $derived(mode.kind !== "multi" && v.stage ? keyOf(v.stage.member, v.stage.source) : null);
  let lastStage: string | null | undefined;
  let said = $state("");
  $effect(() => {
    const id = soloStageId;
    const before = lastStage;
    lastStage = id;
    if (before === undefined || !id || id === before) return;
    untrack(() => {
      void land(v.stage!);
      if (mode.kind === "elected") said = wonWords(v, v.stage!);
    });
  });
</script>

<section class="pane ready" data-testid="ready-list" aria-labelledby="ready-title">
  <p class="sr-only" aria-live="polite" data-testid="win-said">{said}</p>
  <div class="head" class:rr={!!turns}>
    <h2 class="card-title" id="ready-title" tabindex="-1" bind:this={heading}>Ready to play</h2>
    <span class="chip num" aria-label={`${rows.length} ${rows.length === 1 ? "source" : "sources"}`}>{rows.length}</span>
    {#if turns}
      <div class="rule" data-testid="room-mode" data-mode={mode.kind} data-aim={AIM.turns} data-opens="sequencer">
        <span class="sr-only">{MODE_LABEL[mode.kind]} mode.</span>
        <TurnStatus {turns} />
      </div>
      <span class="ctl">
        {#if isHost}
          <button class="btn btn-sm" id="seq-open" data-testid="seq-open" aria-haspopup="dialog" onclick={() => (store.sequencerOpen = true)}><Icon name="list" size={14} />Sequence</button>
        {/if}
        {#if canPass}
          <button class="btn btn-sm" data-testid="pass-turn" aria-label={passName} onclick={() => void store.passTurn()}>
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d={MARK_PATH.passed} /></svg>Pass
          </button>
        {/if}
      </span>
      {#if turns.now.length}
        <div class="bar" role="group" aria-label={summary} data-testid="round-bar">
          <TurnSlots played={turns.now} {at} label="Slots in this round" variant="bar" />
        </div>
      {/if}
    {:else}
      <p class="rule" data-testid="room-mode" data-mode={mode.kind}>
        <span class="sr-only">{MODE_LABEL[mode.kind]} mode.</span>
        {#if mode.kind === "open"}Anyone can put a share or a queue on stage.
        {:else if mode.kind === "elected"}One vote each, for a share or a queue. The most voted holds the stage.
        {:else if mode.kind === "roundRobin"}Every <b class="num">{fmtTurn(mode.turnMs)}</b> the stage moves to the next member in the turn order. The numbers give the order.
        {:else if mode.kind === "multi"}Up to four play at once. Join with your own share or queue to take a seat. The numbers give the seats.
        {:else}The stage plays the queue, each friend's songs in turn. <b>#</b> is a song's place.{/if}
      </p>
    {/if}
    {#if rows.length}
      <button class="icon-btn listfold" data-testid="list-fold" bind:this={foldBtn} aria-expanded={!folded} aria-controls="ready-body" aria-label="Show every row" title={folded ? "Unfold the rows" : "Fold to a strip of pucks"} onclick={() => (listFold.choice = !folded)}><Icon name="chevron" size={16} /></button>
    {/if}
  </div>
  {#if folded}
    <ul class="strip" id="ready-body" aria-label="Sources">
      {#each split.active as row (`${row.member}:${row.source}`)}
        <SourcePuck {row} show={() => void show(row)} won={sameKey(win.row, row.member, row.source)} />
      {/each}
      {#if split.waiting.length}
        <li class="puck waiting">
          <button class="face" data-testid="waiting-puck" title={split.title} onclick={() => void show(null)}>
            <span class="minis" aria-hidden="true">{#each split.waiting.slice(0, 3) as w (`${w.member}:${w.source}`)}{@const wm = findMember(v, w.member)}{#if wm}<Avatar look={decode(wm.look, wm.avatar)} size={18} seed={wm.idx} />{/if}{/each}</span>
            {split.waiting.length} waiting<span class="sr-only">: {split.title}</span>
          </button>
        </li>
      {/if}
    </ul>
  {:else if rows.length}
    <ul class="rows" id="ready-body" aria-label="Sources">
      {#each split.active as row, i (`${row.member}:${row.source}`)}
        <SourceRow {row} first={split.active[i - 1]?.member !== row.member} {heading} marked={marked === `${row.member}:${row.source}`} won={sameKey(win.row, row.member, row.source)} />
      {/each}
      {#if split.waiting.length}<WaitingCard rows={split.waiting} title={split.title} />{/if}
    </ul>
  {:else}
    <p class="empty muted">Nobody shares or queues yet. Share some audio from the top bar, or add songs above.</p>
  {/if}
</section>

<style>
  .ready { padding: 12px; display: flex; flex-direction: column; gap: 10px; }
  .head { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; min-height: 30px; padding: 0 2px; }
  .rule { flex: 1 1 240px; font-size: 12.5px; color: var(--muted); }
  .rule b { color: var(--text); font-weight: 600; }
  .ready { container: ready / inline-size; }
  .listfold { margin-left: auto; flex: none; background: transparent; border-color: transparent; color: var(--muted); }
  .listfold:hover:not(:disabled) { background: var(--surface-2); color: var(--text); }
  .listfold :global(svg) { transition: transform 0.2s; }
  .listfold[aria-expanded="true"] :global(svg) { transform: rotate(180deg); }
  .head.rr {
    display: grid; grid-template-columns: auto auto minmax(0, 1fr) auto auto; grid-template-areas: "t n s c f" "b b b b b";
    grid-template-rows: minmax(34px, auto) auto; align-items: center; gap: 0 10px;
  }
  .rr > h2 { grid-area: t; }
  .rr > .chip { grid-area: n; }
  .rr > .rule { grid-area: s; display: flex; align-items: center; min-width: 0; flex: none; }
  .rr > .listfold { grid-area: f; margin-left: 8px; }
  .rr > .ctl { grid-area: c; display: inline-flex; align-items: center; gap: 8px; min-height: 34px; }
  .rr > .bar { grid-area: b; padding: 8px 0 12px; }
  .ctl .btn { min-height: 32px; }
  @container ready (max-width: 899px) {
    .head.rr { grid-template-areas: "t n . c f" "s s s s s" "b b b b b"; grid-template-rows: minmax(34px, auto) minmax(34px, auto) auto; }
  }
  .rows { display: flex; flex-direction: column; gap: 6px; }
  .strip { display: flex; gap: 6px; overflow-x: auto; padding: 2px 2px 6px; scroll-snap-type: x proximity; }
  .puck { display: inline-flex; flex: none; scroll-snap-align: start; }
  .puck.waiting { min-height: 40px; border-radius: 999px; border: 1px dashed var(--hairline); color: var(--muted); font-size: 12px; padding: 4px 12px 4px 8px; }
  .waiting .face { display: inline-flex; align-items: center; gap: 7px; padding: 0; border: 0; background: transparent; color: inherit; font: inherit; cursor: pointer; }
  .minis { display: inline-flex; }
  .minis > :global(*) { margin-left: -5px; border-radius: 50%; box-shadow: 0 0 0 2px var(--surface); }
  .minis > :global(*:first-child) { margin-left: 0; }
  .empty { padding: 14px 10px; text-align: center; font-size: 13px; border: 1px dashed var(--hairline); border-radius: 12px; }
</style>
