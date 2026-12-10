<script lang="ts">
  import { onDestroy } from "svelte";
  import { store } from "./store.svelte";
  import { findMember, keyOf } from "./util";
  import { decode } from "./look";
  import { album } from "./album.svelte";
  import Icon from "./Icon.svelte";
  import StageMark from "./StageMark.svelte";
  import StageBar from "./StageBar.svelte";
  import StageBars from "./StageBars.svelte";
  import LookButton from "./LookButton.svelte";
  import StageVisual from "./StageVisual.svelte";
  import { SHAPE, isVisual, lookOf } from "./visuals.ts";
  import FavoriteButton from "./FavoriteButton.svelte";
  import FavoritesButton from "./FavoritesButton.svelte";
  import SeatTile from "./SeatTile.svelte";
  import YourLevel from "./YourLevel.svelte";
  import { queueNote } from "./notice";
  import { startingOwner } from "./ready";
  import { win } from "./win.svelte";
  import { EMPTY_MULTI, freeSeatsText, levelOnOwnRow, seatLayout, stageChip } from "./seats";
  import { joinOffer } from "./join";
  import { AIM } from "./lasers";
  import { IDLE_CARD, PAUSED_TURN, countNote, stageLine } from "./turns";
  import { playMs } from "./effects";
  import { turnLeft } from "./turnclock.svelte";

  const v = $derived(store.view!);
  const multi = $derived(v.mode.kind === "multi");
  const seats = $derived(v.seats);
  const turns = $derived(v.turns);
  const count = turnLeft(() => turns);
  const turnOf = $derived(turns && turns.onStage !== null ? findMember(v, turns.onStage) : undefined);
  const turnLine = $derived(turns && turnOf ? stageLine(turns, turnOf.name, count.left) : null);
  const np = $derived(v.nowPlaying);
  const owner = $derived(np ? findMember(v, np.key.member) : undefined);
  const playing = $derived(store.stagePlaying);
  const mineOnStage = $derived(np?.role === "owner");
  // In Queue mode a live share holds the stage while the queue is empty: say so, and that a queued
  // song takes it back.
  const note = $derived(queueNote({ mode: v.mode.kind, onStage: np && owner ? { kind: np.kind, owner: owner.name, mine: mineOnStage } : null, queued: v.queue.length }));
  // A queued track's title is its own; only a live share has a player to show.
  const song = $derived(np?.kind === "live" ? store.songFor(np.key) : undefined);
  // The sharer's player holds the song paused: the card says so instead of Playing.
  const paused = $derived(store.stagePaused);
  // The owner of a queue on stage has not published it yet: the host waits 5 s for it.
  const starting = $derived(startingOwner(v));
  const startingName = $derived(starting === null ? "" : starting === v.me ? "your" : `${findMember(v, starting)?.name}'s`);
  const stage = $derived(paused ? "paused" : playing ? "playing" : "idle");
  // Round robin: how the turn counts what plays. The length is the one the stage bar shows.
  const lengthMs = $derived(np ? (store.progressFor(np.key)?.lengthMs ?? (np.durationMs === null ? null : playMs(np.durationMs, np.effects))) : null);
  const counts = $derived(turns && np && turns.onStage !== null ? countNote(turns, np.kind === "live", !!song, lengthMs) : null);

  // A visual dresses the one row on stage, so Multi's seats show none.
  const look = $derived(lookOf(store.settings));
  const visual = $derived(!multi && isVisual(look) ? look : null);
  const shape = $derived(visual ? SHAPE[visual] : null);
  let rowEl: HTMLElement | undefined = $state();
  let coverEl: HTMLElement | undefined = $state();
  // A ring visual holds its place with a disc while the song has no cover.
  const disc = $derived(!song?.art && !!np && !!shape?.ring);

  // The room takes its color from the song's cover. `App` turns the palette into the root's tokens.
  const art = $derived(song?.art ?? null);
  $effect(() => album.follow(art));
  onDestroy(() => album.follow(null));

  let width = $state(1000);
  const layout = $derived(seatLayout(seats.length, width));
  const offer = $derived(joinOffer(v));
  const free = $derived(freeSeatsText(seats.length));
  const seatsAtOpen = new Set(store.view!.seats.map((s) => keyOf(s.key.member, s.key.source)));

  // Skipping the last track removes the Skip button with focus in it. Svelte detaches it before
  // any teardown runs, so note the focus before the page changes and give it to the heading after.
  // A click leaves the focus on Skip too, so only a focus the keyboard showed scrolls to the heading.
  let heading: HTMLHeadingElement;
  let skipHadFocus = false;
  let skipFocusShown = false;
  $effect.pre(() => {
    void seats;
    skipHadFocus = document.activeElement?.closest("[data-testid='stage-skip']") != null;
    skipFocusShown = skipHadFocus && document.activeElement!.matches(":focus-visible");
  });
  $effect(() => {
    void seats;
    if (skipHadFocus && (document.activeElement === null || document.activeElement === document.body)) heading.focus({ preventScroll: !skipFocusShown });
  });
</script>

<section
  class="pane stage"
  class:landed={win.stage}
  data-testid="stage-card"
  data-mode={v.mode.kind}
  data-aim={AIM.stage}
  data-state={stage}
  data-look={look}
  data-visual={visual ? "" : null}
  data-ring={shape?.ring ? "" : null}
  data-under={shape?.under ? "" : null}
  data-thump={shape?.thump ? "" : null}
  aria-labelledby="stage-title"
  bind:clientWidth={width}
>
  {#if visual}<StageVisual {visual} {stage} row={rowEl} cover={coverEl} hasCover={!!song?.art} />{/if}
  <div class="top">
    <div class="head">
      <h2 class="card-title" id="stage-title" tabindex="-1" bind:this={heading}>Stage</h2>
      {#if multi}<span class="chip chip-multi" data-testid="stage-chip">{stageChip(seats.length)}</span><FavoritesButton />{/if}
    </div>
    {#if turnLine}<span class="turnline num trunc" data-testid="stage-turn"><bdi>{turnLine}</bdi></span>{/if}
    {#if multi}<YourLevel ownRow={levelOnOwnRow(width)} />{/if}
  </div>
  {#if multi}
    <div class="mix" role="group" aria-labelledby="mix-name" data-testid="stage-mix">
      <div class="mixhead">
        <Icon name="users" size={15} /><b id="mix-name">Stage mix</b><span class="muted">Each seat's level is shared: everyone hears the same mix</span>
        <span class="bars"><LookButton /></span>
      </div>
      {#if seats.length}
        <div class="seats" data-layout={layout.hero ? "hero" : `c${layout.columns}`} data-testid="stage-seats">
          {#each seats as seat, i (keyOf(seat.key.member, seat.key.source))}
            <SeatTile {seat} hero={layout.hero} number={i + 1} cover={layout.cover} compact={layout.compact} fresh={!seatsAtOpen.has(keyOf(seat.key.member, seat.key.source))} />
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
  {:else}
    <div class="row" bind:this={rowEl}>
      {#if song?.art}<div class="art-glow" bind:this={coverEl}><img class="art" class:art-paused={paused} src={song.art} alt="" width="112" height="112" data-testid="stage-art" /></div>
      {:else if disc}<div class="art-glow" bind:this={coverEl}><div class="art-none" aria-hidden="true" data-testid="stage-art-none">♪</div></div>{/if}
      <div class="who">
        {#if np && owner}
          {@const title = song?.title ?? np.title}
          <p class="title" data-testid="stage-label" title={title}><bdi>{title}</bdi></p>
          <p class="owner muted" data-testid="stage-owner"><Icon name={np.sourceKind} size={14} /><span class="trunc">{#if song?.artist}<bdi data-testid="stage-artist">{song.artist}</bdi>{" · "}{/if}<span class="owner-alien"><StageMark look={decode(owner.look, owner.avatar)} size={16} seed={owner.idx} mark={store.stageMarkOf(owner)} /></span><bdi>{owner.name}</bdi>{#if mineOnStage}{" (you)"}{/if}</span></p>
        {:else}
          <p class="title idle-text">Nothing on stage</p>
          <p class="owner muted" data-testid={note ? "stage-queue-note" : "stage-idle"}>{note ?? (turns ? IDLE_CARD : "Share some audio, or take the stage from a member's source.")}</p>
        {/if}
        <StageBars />
      </div>
      <!-- One column under the state, so the title keeps its width. The heart comes and goes with
           the song, so it is last and moves nothing when it does. -->
      <div class="side" data-testid="stage-side">
        {#if paused}
          <span class="chip chip-paused" data-testid="stage-state">{turns ? PAUSED_TURN : "Paused"}</span>
        {:else}
          <span class="state num" class:live={playing} data-testid="stage-state">
            {#if starting !== null}Starting…<span class="sr-only">, waiting for {startingName} app to start the queue</span>{:else if playing}<i class="dot live"></i>Playing{:else}Idle{/if}
          </span>
        {/if}
        <LookButton />
        <FavoritesButton />
        <FavoriteButton song={store.stageSong} />
      </div>
    </div>
    {#if np && owner}<StageBar {np} {song} ownerName={owner.name} />{/if}
    {#if np && owner && note}<p class="hint muted" data-testid="stage-queue-note">{note}</p>{/if}
    {#if np && owner && counts}<p class="hint muted" data-testid="stage-count-note">{counts}</p>{/if}
  {/if}
  <p class="sr-only" aria-live="polite" data-testid="stage-said">{store.stageSaid}</p>
</section>

<style>
  /* A stacking context of its own, so a visual's canvases can sit under the card's text and over it. */
  .stage { position: relative; isolation: isolate; padding: 16px 18px; display: flex; flex-direction: column; gap: 12px; }
  .stage.landed { animation: landed 0.7s ease-out; }
  @keyframes landed { from { box-shadow: 0 0 0 0 color-mix(in srgb, var(--accent) 60%, transparent); } to { box-shadow: 0 0 0 18px transparent; } }
  :global(:root[data-motion="reduce"]) .stage.landed { outline: 2px solid var(--accent); outline-offset: 2px; }
  .top { display: flex; align-items: center; justify-content: space-between; gap: 8px 12px; flex-wrap: wrap; min-height: 20px; }
  .head { display: flex; align-items: center; gap: 10px; }
  .chip-multi { color: var(--accent-text); border-color: var(--accent); background: var(--live-soft); font-weight: 600; }
  .turnline { flex: 1 1 0; min-width: 0; font-weight: 600; }
  .row { display: flex; align-items: center; gap: 18px; }
  .who { flex: 1; min-width: 0; }
  .title { font-size: 22px; font-weight: 700; letter-spacing: -0.01em; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .idle-text { color: var(--muted); }
  /* The wrapper holds the art's place while the image loads. The art floats on the ground. */
  .art-glow { position: relative; flex: none; width: 112px; height: 112px; }
  /* What a visual needs around the row (`SHAPE` in `visuals.ts`). One that runs under the title
     moves the title up and keeps the row's lower half for itself, as the bars have it. One that
     rings the cover gives it 10 px more room above and below. */
  .stage[data-visual] .row { position: relative; min-height: 112px; }
  .stage[data-under] .who { align-self: flex-start; padding-top: 10px; }
  .stage[data-ring] .row { margin: 10px 0; }
  .stage[data-ring] .art-glow { margin-left: 8px; }
  .stage[data-thump] .art-glow { will-change: transform; }
  .art { position: relative; display: block; width: 112px; height: 112px; border-radius: var(--radius); object-fit: cover; background: var(--row); box-shadow: var(--art-shadow); }
  /* The place of a cover that is not there, so the ring has something to ring. It floats on the
     ground as the art does. */
  .art-none { position: relative; display: grid; place-items: center; width: 112px; height: 112px; border-radius: 50%; background: radial-gradient(circle at 35% 30%, color-mix(in srgb, var(--mood-2) 55%, var(--surface)), color-mix(in srgb, var(--mood-1) 60%, var(--surface-2)) 70%); color: #fff; font-size: 34px; box-shadow: inset 0 0 0 1px rgba(255, 255, 255, 0.12), var(--art-shadow); }
  .owner { display: flex; align-items: center; gap: 6px; margin-top: 2px; }
  .owner :global(svg) { flex: none; }
  /* The state, then the look picker, the favorites and the heart: one right edge, one size and one
     gap, from the row's top, so each keeps its place whatever the look and whatever is on stage. A
     ring's row starts 10 px lower, which the column takes back. */
  .side { flex: none; align-self: flex-start; display: flex; flex-direction: column; align-items: flex-end; gap: 2px; --fav-size: var(--control-h-sm); }
  .side > :first-child { min-height: 20px; }
  .side :global(.icon-btn) { width: var(--control-h-sm); height: var(--control-h-sm); }
  .stage[data-ring] .side { margin-top: -10px; }
  .owner-alien { display: inline-block; vertical-align: -3px; margin-right: 4px; }
  /* The owner's on-stage mark reaches about 10 px past its 16 px alien. The line truncates its text,
     which clips, so it gets that much room on the sides the mark can reach, and keeps its place. */
  .owner .trunc { padding: 10px 0 10px 10px; margin: -10px 0 -10px -10px; }
  .state { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; font-weight: 600; color: var(--muted); }
  .state.live { color: var(--green-text); }
  .hint { font-size: 13px; }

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
