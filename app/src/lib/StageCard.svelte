<script lang="ts">
  import { onDestroy } from "svelte";
  import { store } from "./store.svelte";
  import { findMember } from "./util";
  import { decode } from "./look";
  import { album } from "./album.svelte";
  import Icon from "./Icon.svelte";
  import StageMark from "./StageMark.svelte";
  import StageBar from "./StageBar.svelte";
  import StageBars from "./StageBars.svelte";
  import StageVisual from "./StageVisual.svelte";
  import { SHAPE, isVisual, lookOf } from "./visuals.ts";
  import FavoriteButton from "./FavoriteButton.svelte";
  import FavoritesButton from "./FavoritesButton.svelte";
  import { queueNote } from "./notice";
  import ListenControl from "./ListenControl.svelte";
  import ListenNote from "./ListenNote.svelte";
  import { AIM } from "./lasers";

  const v = $derived(store.view!);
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
  const stage = $derived(paused ? "paused" : playing ? "playing" : "idle");

  const look = $derived(lookOf(store.settings));
  const visual = $derived(isVisual(look) ? look : null);
  const shape = $derived(visual ? SHAPE[visual] : null);
  let rowEl: HTMLElement | undefined = $state();
  let coverEl: HTMLElement | undefined = $state();
  // A ring visual holds its place with a disc while the song has no cover.
  const disc = $derived(!song?.art && !!np && !!shape?.ring);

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

<section
  class="pane stage"
  data-testid="stage-card"
  data-aim={AIM.stage}
  data-state={stage}
  data-look={look}
  data-visual={visual ? "" : null}
  data-ring={shape?.ring ? "" : null}
  data-under={shape?.under ? "" : null}
  data-thump={shape?.thump ? "" : null}
  aria-labelledby="stage-title"
>
  {#if visual}<StageVisual {visual} {stage} row={rowEl} cover={coverEl} hasCover={!!song?.art} />{/if}
  <div class="top">
    <h2 class="card-title" id="stage-title" tabindex="-1" bind:this={heading}>Stage</h2>
    <!-- What you hear sits with what is on stage. Mix's volumes are on the sources in "In the room". -->
    <span class="listen"><span class="muted lab" aria-hidden="true">Listen</span><ListenControl /></span>
  </div>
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
        <p class="owner muted" data-testid={note ? "stage-queue-note" : null}>{note ?? "Share some audio, or take the stage from a member's source."}</p>
      {/if}
      <StageBars />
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
      <FavoritesButton />
    </div>
  </div>
  {#if np && owner}<StageBar {np} {song} ownerName={owner.name} />{/if}
  {#if np && owner && note}<p class="hint muted" data-testid="stage-queue-note">{note}</p>{/if}
  <ListenNote />
</section>

<style>
  /* A stacking context of its own, so a visual's canvases can sit under the card's text and over it. */
  .stage { position: relative; isolation: isolate; padding: 16px 18px; display: flex; flex-direction: column; gap: 12px; }
  .stage[data-visual] { overflow: hidden; }
  .top { display: flex; align-items: center; justify-content: space-between; gap: 8px 12px; flex-wrap: wrap; min-height: 20px; }
  .listen { display: inline-flex; align-items: center; gap: 8px; }
  .lab { font-size: 12px; }
  .row { display: flex; align-items: center; gap: 18px; }
  .who { flex: 1; min-width: 0; }
  .title { font-size: 22px; font-weight: 700; letter-spacing: -0.01em; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .idle-text { color: var(--muted); }
  /* The wrapper holds the art's place while the image loads. The art floats on the ground. */
  .art-glow { position: relative; flex: none; width: 112px; height: 112px; }
  /* What a visual needs around the row (`SHAPE` in `visuals.ts`). One that runs under the title
     moves the title up and keeps the row's lower half for itself, as the bars have it. One that
     rings the cover gives it 10 px more room above and below. A visual's button floats at the
     row's bottom right, out of the ribbons' way. */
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
  .side { flex: none; display: flex; flex-direction: column; align-items: flex-end; gap: 2px; }
  .owner-alien { display: inline-block; vertical-align: -3px; margin-right: 4px; }
  /* The owner's on-stage mark reaches about 10 px past its 16 px alien. The line truncates its text,
     which clips, so it gets that much room on the sides the mark can reach, and keeps its place. */
  .owner .trunc { padding: 10px 0 10px 10px; margin: -10px 0 -10px -10px; }
  .state { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; font-weight: 600; color: var(--muted); }
  .state.live { color: var(--green-text); }
  .hint { font-size: 13px; }
</style>
