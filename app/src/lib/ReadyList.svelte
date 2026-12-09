<script lang="ts">
  import { store } from "./store.svelte";
  import { fmtTurn } from "./util";
  import { MODE_LABEL } from "./modes";
  import { readyRows } from "./ready";
  import SourceRow from "./SourceRow.svelte";

  const v = $derived(store.view!);
  const mode = $derived(v.mode);
  const rows = $derived(readyRows(v));
  const isHost = $derived(v.me === v.host);
  let heading = $state<HTMLElement>();
</script>

<section class="pane ready" data-testid="ready-list" aria-labelledby="ready-title">
  <div class="head">
    <h2 class="card-title" id="ready-title" tabindex="-1" bind:this={heading}>Ready to play</h2>
    <span class="chip num" aria-label={`${rows.length} ${rows.length === 1 ? "source" : "sources"}`}>{rows.length}</span>
    <p class="rule" data-testid="room-mode" data-mode={mode.kind}>
      <span class="sr-only">{MODE_LABEL[mode.kind]} mode.</span>
      {#if mode.kind === "open"}Anyone can put a share or a queue on stage.
      {:else if mode.kind === "elected"}One vote each, for a share or a queue. The most voted holds the stage.
      {:else if mode.kind === "roundRobin"}Every <b class="num">{fmtTurn(mode.turnMs)}</b> the stage moves to the next member in the turn order. The numbers give the order.
      {:else if mode.kind === "multi"}Up to four play at once. Join with your own share or queue to take a seat. The numbers give the seats.
      {:else}The stage plays the queue, each friend's songs in turn. <b>#</b> is a song's place.{/if}
    </p>
    {#if mode.kind === "roundRobin" && isHost}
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
  .turn { display: inline-flex; align-items: center; gap: 6px; margin-left: auto; }
  .turn input { width: 72px; min-height: 32px; }
  .rows { display: flex; flex-direction: column; gap: 6px; }
  .empty { padding: 14px 10px; text-align: center; font-size: 13px; border: 1px dashed var(--hairline); border-radius: 12px; }
</style>
