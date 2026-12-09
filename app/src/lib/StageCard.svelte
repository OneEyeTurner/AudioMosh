<script lang="ts">
  import { onDestroy } from "svelte";
  import { store } from "./store.svelte";
  import { findMember, keyOf } from "./util";
  import { album } from "./album.svelte";
  import Icon from "./Icon.svelte";
  import StageBars from "./StageBars.svelte";
  import SeatTile from "./SeatTile.svelte";
  import YourLevel from "./YourLevel.svelte";
  import { queueNote } from "./notice";
  import { EMPTY_MULTI, freeSeatsText, levelOnOwnRow, seatLayout, stageChip } from "./seats";
  import { joinOffer } from "./join";

  const v = $derived(store.view!);
  const multi = $derived(v.mode.kind === "multi");
  const seats = $derived(v.seats);
  const first = $derived(v.nowPlaying);
  const firstOwner = $derived(first ? findMember(v, first.key.member) : undefined);
  const playing = $derived(store.stagePlaying);
  // In Queue mode a live share holds the stage while the queue is empty: say so, and that a queued
  // song takes it back.
  const note = $derived(queueNote({ mode: v.mode.kind, onStage: first && firstOwner ? { kind: first.kind, owner: firstOwner.name, mine: first.role === "owner" } : null, queued: v.queue.length }));
  // The sharer's player holds the song paused: the card says so instead of Playing.
  const paused = $derived(store.stagePaused);

  // The room takes its color from the first seat's cover. `App` turns the palette into the root's tokens.
  const art = $derived(first?.kind === "live" ? (store.songFor(first.key)?.art ?? null) : null);
  $effect(() => album.follow(art));
  onDestroy(() => album.follow(null));

  // The seats lay out by the card's own width, not the window's: `seats.ts` decides.
  let width = $state(1000);
  const layout = $derived(seatLayout(seats.length, width));
  const offer = $derived(joinOffer(v));
  const free = $derived(freeSeatsText(seats.length));
  // A tile that joins after the card showed grows in. Those it opened with do not.
  const known = new Set(store.view!.seats.map((s) => keyOf(s.key.member, s.key.source)));

  // Skipping the last track removes the Skip button with focus in it. Svelte detaches it before
  // any teardown runs, so note the focus before the page changes and give it to the heading after.
  let heading: HTMLHeadingElement;
  let skipHadFocus = false;
  $effect.pre(() => {
    void seats;
    skipHadFocus = document.activeElement?.closest("[data-testid='stage-skip']") != null;
  });
  $effect(() => {
    void seats;
    if (skipHadFocus && (document.activeElement === null || document.activeElement === document.body)) heading.focus();
  });
</script>

<section class="pane stage" data-testid="stage-card" data-mode={v.mode.kind} data-state={paused ? "paused" : playing ? "playing" : "idle"} aria-labelledby="stage-title" bind:clientWidth={width}>
  <div class="top">
    <div class="head">
      <h2 class="card-title" id="stage-title" tabindex="-1" bind:this={heading}>Stage</h2>
      {#if multi}<span class="chip chip-multi" data-testid="stage-chip">{stageChip(seats.length)}</span>{/if}
    </div>
    {#if multi}<YourLevel ownRow={levelOnOwnRow(width)} />{/if}
  </div>
  {#if multi}
    <div class="mix" role="group" aria-labelledby="mix-name" data-testid="stage-mix">
      <div class="mixhead">
        <Icon name="users" size={15} /><b id="mix-name">Stage mix</b><span class="muted">Each seat's level is shared: everyone hears the same mix</span>
        {#if seats.length > 1}<span class="bars"><StageBars sounding={playing} /></span>{/if}
      </div>
      {#if seats.length}
        <div class="seats" data-layout={layout.hero ? "hero" : `c${layout.columns}`} data-testid="stage-seats">
          {#each seats as seat, i (keyOf(seat.key.member, seat.key.source))}
            <SeatTile {seat} hero={layout.hero} multi number={i + 1} cover={layout.cover} compact={layout.compact} fresh={!known.has(keyOf(seat.key.member, seat.key.source))} />
          {/each}
        </div>
      {:else}
        <div class="idle">
          <p class="title idle-text">Nothing on stage</p>
          <p class="muted" data-testid="stage-empty">{EMPTY_MULTI}</p>
        </div>
      {/if}
      {#if free}
        <div class="free" data-testid="stage-free">
          <span class="dots" aria-hidden="true">{#each { length: 4 - seats.length } as _, i (i)}<i></i>{/each}</span>
          <span>{free}</span>
          {#if offer}<button class="btn btn-sm btn-primary" data-testid="stage-join" aria-label={`Join the stage with ${offer.label}`} onclick={() => store.joinStage()}><Icon name="plus" size={14} />Join with <bdi>{offer.label}</bdi></button>{/if}
        </div>
      {/if}
    </div>
  {:else if first}
    <SeatTile seat={seats[0]} hero multi={false} number={1} cover={112} />
    {#if note}<p class="hint muted" data-testid="stage-queue-note">{note}</p>{/if}
  {:else}
    <div class="idle">
      <p class="title idle-text">Nothing on stage</p>
      <p class="muted" data-testid={note ? "stage-queue-note" : null}>{note ?? "Share some audio, or take the stage from a member's source."}</p>
      <StageBars sounding={false} />
    </div>
  {/if}
</section>

<style>
  .stage { padding: 16px 18px; display: flex; flex-direction: column; gap: 12px; }
  .top { display: flex; align-items: center; justify-content: space-between; gap: 8px 12px; flex-wrap: wrap; min-height: 20px; }
  .head { display: flex; align-items: center; gap: 10px; }
  .chip-multi { color: var(--accent-text); border-color: var(--accent); background: var(--live-soft); font-weight: 600; }
  .title { font-size: 22px; font-weight: 700; letter-spacing: -0.01em; }
  .idle-text { color: var(--muted); }
  .hint { font-size: 13px; }

  /* The cyan box holds the seats, each at a level everyone shares. The card around it holds Your level. */
  .mix { display: flex; flex-direction: column; gap: 10px; padding: 10px 12px 12px; border: 1px solid color-mix(in srgb, var(--cyan) 40%, transparent); border-radius: 14px; background: color-mix(in srgb, var(--cyan) 4%, transparent); }
  .mixhead { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; font-size: 12px; color: var(--cyan); }
  .mixhead :global(svg) { flex: none; }
  .mixhead .muted { color: var(--muted); }
  .mixhead .bars { margin-left: auto; }
  .seats { display: grid; gap: 10px; }
  .seats[data-layout="c1"], .seats[data-layout="hero"] { grid-template-columns: minmax(0, 1fr); }
  .seats[data-layout="c2"] { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .seats[data-layout="c3"] { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .seats[data-layout="c4"] { grid-template-columns: repeat(4, minmax(0, 1fr)); }
  .idle { display: flex; flex-direction: column; gap: 2px; }
  .free { display: flex; align-items: center; gap: 10px; padding: 8px 12px; border: 1px dashed var(--border); border-radius: 12px; color: var(--muted); font-size: 13px; }
  .free .btn { margin-left: auto; }
  .dots { display: inline-flex; gap: 4px; }
  .dots i { width: 10px; height: 10px; border-radius: 3px; border: 1px dashed var(--muted); }
</style>
