<script lang="ts">
  import { onDestroy } from "svelte";
  import { store } from "./store.svelte";
  import { findMember } from "./util";
  import { album } from "./album.svelte";
  import Icon from "./Icon.svelte";
  import Avatar from "./Avatar.svelte";
  import StageBar from "./StageBar.svelte";
  import StageBars from "./StageBars.svelte";
  import FavoriteButton from "./FavoriteButton.svelte";
  import { queueNote } from "./notice";
  import ListenControl from "./ListenControl.svelte";
  import ListenNote from "./ListenNote.svelte";
  import { stageLine, timeLeft } from "./turns";
  import { turnClock } from "./turnclock.svelte";

  const v = $derived(store.view!);
  // Round robin with turns: whose turn it is, and how far it has run.
  const turns = $derived(v.mode.kind === "roundRobin" ? v.turns : null);
  const clock = turnClock(() => !!turns && turns.rule.slot.kind === "time" && !turns.finishing && turns.onStage !== null);
  const turnOf = $derived(turns && turns.onStage !== null ? findMember(v, turns.onStage) : undefined);
  const turnLine = $derived(turns && turnOf ? stageLine(turns, turnOf.name, timeLeft(turns, store.viewAt, clock.now)) : null);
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

  // The room takes its color from the song's cover. `App` turns the palette into the root's tokens.
  const art = $derived(song?.art ?? null);
  $effect(() => album.follow(art));
  onDestroy(() => album.follow(null));

  // Skipping the last track removes the Skip button with focus in it. Svelte detaches it before
  // any teardown runs, so note the focus before the page changes and give it to the heading after.
  let heading: HTMLHeadingElement;
  let skipHadFocus = false;
  $effect.pre(() => {
    void np;
    skipHadFocus = document.activeElement?.closest("[data-testid='stage-skip']") != null;
  });
  $effect(() => {
    void np;
    if (skipHadFocus && (document.activeElement === null || document.activeElement === document.body)) heading.focus();
  });
</script>

<section class="pane stage" data-testid="stage-card" data-state={paused ? "paused" : playing ? "playing" : "idle"} aria-labelledby="stage-title">
  <div class="top">
    <h2 class="card-title" id="stage-title" tabindex="-1" bind:this={heading}>Stage</h2>
    {#if turnLine}<span class="turnline num trunc" data-testid="stage-turn"><bdi>{turnLine}</bdi></span>{/if}
    <!-- What you hear sits with what is on stage. Mix's volumes are on the sources in "In the room". -->
    <span class="listen"><span class="muted lab" aria-hidden="true">Listen</span><ListenControl /></span>
  </div>
  <div class="row">
    {#if song?.art}<div class="art-glow"><img class="art" class:art-paused={paused} src={song.art} alt="" width="112" height="112" data-testid="stage-art" /></div>{/if}
    <div class="who">
      {#if np && owner}
        {@const title = song?.title ?? np.title}
        <p class="title" data-testid="stage-label" title={title}><bdi>{title}</bdi></p>
        <p class="owner muted" data-testid="stage-owner"><Icon name={np.sourceKind} size={14} /><span class="trunc">{#if song?.artist}<bdi data-testid="stage-artist">{song.artist}</bdi>{" · "}{/if}<span class="owner-alien"><Avatar avatar={owner.avatar} size={16} seed={owner.idx} /></span><bdi>{owner.name}</bdi>{#if mineOnStage}{" (you)"}{/if}</span></p>
      {:else}
        <p class="title idle-text">Nothing on stage</p>
        <p class="owner muted" data-testid={note ? "stage-queue-note" : null}>{note ?? "Share some audio, or take the stage from a member's source."}</p>
      {/if}
      <StageBars sounding={playing && !paused} />
    </div>
    <!-- The heart sits under the state, so the title keeps its width. -->
    <div class="side">
      {#if paused}
        <span class="chip chip-paused" data-testid="stage-state">Paused</span>
      {:else}
        <span class="state num" class:live={playing} data-testid="stage-state">
          {#if playing}<i class="dot live"></i>Playing{:else}Idle{/if}
        </span>
      {/if}
      <FavoriteButton />
    </div>
  </div>
  {#if np && owner}<StageBar {np} {song} ownerName={owner.name} />{/if}
  {#if np && owner && note}<p class="hint muted" data-testid="stage-queue-note">{note}</p>{/if}
  <ListenNote />
</section>

<style>
  .stage { padding: 16px 18px; display: flex; flex-direction: column; gap: 12px; }
  .top { display: flex; align-items: center; justify-content: space-between; gap: 8px 12px; flex-wrap: wrap; min-height: 20px; }
  .listen { display: inline-flex; align-items: center; gap: 8px; }
  .lab { font-size: 12px; }
  .turnline { flex: 1 1 0; min-width: 0; font-weight: 600; }
  .row { display: flex; align-items: center; gap: 18px; }
  .who { flex: 1; min-width: 0; }
  .title { font-size: 22px; font-weight: 700; letter-spacing: -0.01em; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .idle-text { color: var(--muted); }
  /* The wrapper holds the art's place while the image loads. The art floats on the ground. */
  .art-glow { position: relative; flex: none; width: 112px; height: 112px; }
  .art { position: relative; display: block; width: 112px; height: 112px; border-radius: var(--radius); object-fit: cover; background: var(--row); box-shadow: var(--art-shadow); }
  .owner { display: flex; align-items: center; gap: 6px; margin-top: 2px; }
  .owner :global(svg) { flex: none; }
  .side { flex: none; display: flex; flex-direction: column; align-items: flex-end; gap: 2px; }
  .owner-alien { display: inline-block; vertical-align: -3px; margin-right: 4px; }
  .state { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; font-weight: 600; color: var(--muted); }
  .state.live { color: var(--green-text); }
  .hint { font-size: 13px; }
</style>
