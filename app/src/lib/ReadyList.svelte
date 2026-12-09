<script lang="ts">
  import { store } from "./store.svelte";
  import { MODE_LABEL, fmtTurn, findMember } from "./util";
  import { readyRows } from "./ready";
  import { roundSummary, slotsOf, MARK_PATH } from "./turns";
  import SourceRow from "./SourceRow.svelte";
  import TurnSlots from "./TurnSlots.svelte";
  import TurnStatus from "./TurnStatus.svelte";
  import Icon from "./Icon.svelte";

  const v = $derived(store.view!);
  const mode = $derived(v.mode);
  const rows = $derived(readyRows(v));
  const isHost = $derived(v.me === v.host);
  // Round robin with turns has its own header. A 0.4.0 host sends none: the old line stays.
  const turns = $derived(mode.kind === "roundRobin" ? v.turns : null);
  const onStage = $derived(turns && turns.onStage !== null ? turns.onStage : null);
  const at = $derived(turns && onStage !== null ? turns.at : null);
  const nowName = $derived(onStage === null ? null : (findMember(v, onStage)?.name ?? null));
  const nextName = $derived(turns?.nextUp == null ? null : (findMember(v, turns.nextUp)?.name ?? null));
  const summary = $derived(turns ? roundSummary(turns.round, slotsOf(turns.now, at), nowName, nextName) : "");
  // Pass ends the turn on stage: the member on it, or the host.
  const canPass = $derived(onStage !== null && (isHost || onStage === v.me));
  const passName = $derived(onStage === v.me ? "Pass: your turn ends now" : `Pass: ${nowName}'s turn ends now`);
  let heading = $state<HTMLElement>();
</script>

<section class="card ready" data-testid="ready-list" aria-labelledby="ready-title">
  <div class="head" class:rr={!!turns}>
    <h2 class="card-title" id="ready-title" tabindex="-1" bind:this={heading}>Ready to play</h2>
    <span class="chip num" aria-label={`${rows.length} ${rows.length === 1 ? "source" : "sources"}`}>{rows.length}</span>
    {#if turns}
      <div class="rule" data-testid="room-mode" data-mode={mode.kind}>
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
          <TurnSlots played={turns.now} {at} label="Slots in this round" size="bar" />
        </div>
      {/if}
    {:else}
      <!-- What the mode means for the buttons on the rows below. The top bar's chip shows the mode. -->
      <p class="rule" data-testid="room-mode" data-mode={mode.kind}>
        <span class="sr-only">{MODE_LABEL[mode.kind]} mode.</span>
        {#if mode.kind === "open"}Anyone can put a share or a queue on stage.
        {:else if mode.kind === "elected"}One vote each, for a share or a queue. The most voted holds the stage.
        {:else if mode.kind === "roundRobin"}Every <b class="num">{fmtTurn(mode.turnMs)}</b> the stage moves to the next member in the turn order. The numbers give the order.
        {:else}The stage plays the queue, each friend's songs in turn. <b>#</b> is a song's place.{/if}
      </p>
    {/if}
  </div>
  {#if rows.length}
    <ul class="rows" aria-label="Sources">
      {#each rows as row, i (`${row.member}:${row.source}`)}
        <SourceRow {row} first={rows[i - 1]?.member !== row.member} {heading} />
      {/each}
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
  /* The header is a grid, so its rows never depend on this turn's words or on whether Pass shows.
     Below 900 px the status line takes a row of its own. */
  .ready { container: ready / inline-size; }
  .head.rr {
    display: grid; grid-template-columns: auto auto minmax(0, 1fr) auto; grid-template-areas: "t n s c" "b b b b";
    grid-template-rows: minmax(34px, auto) auto; align-items: center; gap: 0 10px;
  }
  .rr > h2 { grid-area: t; }
  .rr > .chip { grid-area: n; }
  .rr > .rule { grid-area: s; display: flex; align-items: center; min-width: 0; flex: none; }
  .rr > .ctl { grid-area: c; display: inline-flex; align-items: center; gap: 8px; min-height: 34px; }
  .rr > .bar { grid-area: b; padding: 8px 0 12px; }
  .ctl .btn { min-height: 32px; }
  @container ready (max-width: 899px) {
    .head.rr { grid-template-areas: "t n . c" "s s s s" "b b b b"; grid-template-rows: minmax(34px, auto) minmax(34px, auto) auto; }
  }
  .rows { display: flex; flex-direction: column; gap: 6px; }
  .empty { padding: 14px 10px; text-align: center; font-size: 13px; border: 1px dashed var(--hairline); border-radius: 12px; }
</style>
