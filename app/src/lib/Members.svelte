<script lang="ts">
  import { store } from "./store.svelte";
  import type { MemberView, SourceView } from "./api";
  import { MODE_LABEL, QUEUE_SOURCE, fmtTurn } from "./util";
  import Icon from "./Icon.svelte";
  import SayBox from "./SayBox.svelte";
  import TalkingAlien from "./TalkingAlien.svelte";
  import SourceRow from "./SourceRow.svelte";

  const v = $derived(store.view!);
  const mode = $derived(v.mode);
  let confirming = $state<number | null>(null);

  /** In Open mode my queue is a row I can put on stage while it waits. Once on stage, its source
   * is published and listed like any other. */
  function myQueueRow(m: MemberView): SourceView | null {
    if (v.mode.kind !== "open" || m.sources.some((s) => s.id === QUEUE_SOURCE)) return null;
    const n = v.queue.filter((q) => q.owner === v.me).length;
    if (!n) return null;
    return { id: QUEUE_SOURCE, label: n === 1 ? "Your queue, 1 track" : `Your queue, ${n} tracks`, kind: "file" };
  }
</script>

<section class="card list">
  <h2 class="card-title">In the room <span class="num">{v.members.length}</span></h2>
  <!-- What the mode means for the buttons on the sources below. The header's switch shows the mode. -->
  <p class="rule" data-testid="room-mode" data-mode={mode.kind}>
    <span class="sr-only">{MODE_LABEL[mode.kind]} mode.</span>
    {#if mode.kind === "open"}Press <Icon name="stage" size={13} /><span class="sr-only">the Put on stage button</span> on any source to take the stage.
    {:else if mode.kind === "elected"}Vote with <Icon name="check" size={13} /><span class="sr-only">a source's Vote button</span>, one vote each. The most voted source takes the stage.
    {:else if mode.kind === "roundRobin"}Every <b class="num">{fmtTurn(mode.turnMs)}</b> the stage moves to the next member down this list.
    {:else}The stage plays the queue, each friend's songs in turn.{/if}
  </p>
  <ul class="members">
    {#each v.members as m (m.idx)}
      {@const queueRow = m.idx === v.me ? myQueueRow(m) : null}
      <li class="member" data-testid={`member-${m.idx}`}>
        <div class="head">
          <TalkingAlien member={m} />
          <span class="name trunc"><bdi>{m.name}</bdi>{#if m.lovesCurrent}<span class="sr-only">, loves the song on stage</span>{/if}</span>
          {#if m.idx === v.host}<span class="chip chip-host"><Icon name="crown" size={11} />Host</span>{/if}
          {#if m.idx === v.me}<span class="chip chip-you">You</span>{/if}
          {#if m.away}<span class="chip" data-testid={`away-${m.idx}`} title="Their connection dropped. The room keeps their place for a short while.">Reconnecting…</span>{/if}
          {#if m.idx === v.nextHost && v.me === v.host}<span class="chip" data-testid={`next-host-${m.idx}`} title="Hosts the room when you leave">Next host</span>{/if}
          {#if v.me === v.host && m.idx !== v.me && m.idx !== v.nextHost}
            <button class="icon-btn" data-testid={`make-next-host-${m.idx}`} aria-label={`Make ${m.name} the next host`} title="Make next host" onclick={() => void store.setHeir(m.idx)}><Icon name="crown" /></button>
          {/if}
          {#if v.me === v.host && m.idx !== v.me}
            <button class="icon-btn" data-testid={`kick-${m.idx}`} aria-label={`Kick ${m.name}`} title="Kick" onclick={() => (confirming = m.idx)}><Icon name="kick" /></button>
          {/if}
        </div>
        {#if m.idx === v.me}<SayBox />{/if}
        {#if confirming === m.idx}
          <div class="confirm" role="group" aria-label={`Confirm kicking ${m.name}`}>
            <span>Remove <bdi>{m.name}</bdi>?</span>
            <button class="btn btn-sm btn-danger solid" data-testid={`kick-confirm-${m.idx}`} onclick={() => { confirming = null; void store.kick(m.idx); }}>Kick</button>
            <button class="btn btn-sm" onclick={() => (confirming = null)}>Cancel</button>
          </div>
        {/if}
        {#if m.sources.length || queueRow}
          <ul class="sources">
            {#each m.sources as s (s.id)}<SourceRow member={m} source={s} />{/each}
            {#if queueRow}<SourceRow member={m} source={queueRow} />{/if}
          </ul>
        {:else}
          <p class="empty muted">Not sharing</p>
        {/if}
      </li>
    {/each}
  </ul>
  <!-- What the aliens say, read out politely and a little at a time (see `bubbles.ts`). -->
  <p class="sr-only" aria-live="polite" data-testid="bubble-said">{store.bubbleSaid}</p>
</section>

<style>
  .list { padding: 14px; display: flex; flex-direction: column; gap: 10px; }
  .rule { font-size: 13px; color: var(--muted); margin-top: -2px; }
  .rule :global(svg) { vertical-align: -2px; color: var(--text); }
  .rule b { color: var(--text); font-weight: 600; }
  .members { display: flex; flex-direction: column; gap: 6px; }
  .member { padding: 8px; border-radius: var(--radius-sm); background: var(--surface-2); }
  .head { display: flex; align-items: center; gap: 8px; }
  .name { font-weight: 600; flex: 1; }
  .confirm { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; margin: 8px 0 2px; font-size: 13px; }
  .confirm span { flex: 1; min-width: 100px; }
  .sources { margin-top: 6px; display: flex; flex-direction: column; gap: 2px; }
  .empty { padding: 4px 0 0 40px; font-size: 13px; }
</style>
