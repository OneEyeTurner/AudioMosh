<script lang="ts">
  import { store } from "./store.svelte";
  import { findMember } from "./util";
  import * as api from "./api";
  import { BARS, artHue, barHeights, wantLevels } from "./levels";
  import Icon from "./Icon.svelte";
  import Avatar from "./Avatar.svelte";
  import StageBar from "./StageBar.svelte";
  import FavoriteButton from "./FavoriteButton.svelte";
  import { queueNote } from "./notice";
  import ListenControl from "./ListenControl.svelte";
  import ListenNote from "./ListenNote.svelte";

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

  // The bars follow the stage's band levels, which the backend measures from what this member
  // hears. It sends them only while the page asks: the stage plays, the window shows, motion is
  // allowed and Settings does not cover the room.
  const root = document.documentElement;
  let levels = $state<number[] | null>(null);
  let visible = $state(document.visibilityState === "visible");
  let reduce = $state(root.dataset.motion === "reduce");
  $effect(() => {
    const onVisible = () => (visible = document.visibilityState === "visible");
    document.addEventListener("visibilitychange", onVisible);
    // `App` sets the motion on the root from Settings and the system.
    const motion = new MutationObserver(() => (reduce = root.dataset.motion === "reduce"));
    motion.observe(root, { attributes: true, attributeFilter: ["data-motion"] });
    let off: (() => void) | undefined;
    let gone = false;
    // A frame already on its way when the page stopped asking must not stay up.
    const show = (l: number[]) => {
      if (want) levels = l;
    };
    void api.onStageLevels(show).then((f) => (gone ? f() : (off = f)));
    return () => {
      gone = true;
      off?.();
      document.removeEventListener("visibilitychange", onVisible);
      motion.disconnect();
      void api.setStageLevels(false).catch(() => {});
    };
  });
  // A paused share may still send silence: its bars rest, as on an empty stage.
  const sounding = $derived(playing && !paused);
  const want = $derived(wantLevels(sounding, reduce, visible, store.settingsOpen));
  $effect(() => {
    // A page that asks again starts the bars at rest, as the backend does.
    if (!want) levels = null;
    void api.setStageLevels(want).catch(() => {});
  });
  const heights = $derived(barHeights(sounding, reduce, levels));

  // The bars take the hue of the song's art, when it has one with some color. A string, so a new
  // song list with the same art does not run the effect again.
  const art = $derived(song?.art);
  let hue = $state<number | null>(null);
  $effect(() => {
    const src = art;
    hue = null;
    if (!src) return;
    let live = true;
    const img = new Image();
    img.onload = () => {
      // A 16 x 16 sample is plenty for a hue. The art is a `data:` URL, so the canvas stays readable.
      const c = document.createElement("canvas");
      c.width = c.height = 16;
      const ctx = c.getContext("2d", { willReadFrequently: true });
      if (!live || !ctx) return;
      ctx.drawImage(img, 0, 0, 16, 16);
      hue = artHue(ctx.getImageData(0, 0, 16, 16).data);
    };
    img.src = src;
    return () => {
      live = false;
    };
  });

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

<section class="card stage" data-testid="stage-card" data-state={paused ? "paused" : playing ? "playing" : "idle"} aria-labelledby="stage-title">
  <div class="top">
    <h2 class="card-title" id="stage-title" tabindex="-1" bind:this={heading}>Stage</h2>
    <!-- What you hear sits with what is on stage. Mix's volumes are on the sources in "In the room". -->
    <span class="listen"><span class="muted lab" aria-hidden="true">Listen</span><ListenControl /></span>
  </div>
  <div class="row">
    <div class="eq" class:on={heights !== null} class:tinted={hue !== null} style:--eq-hue={hue} aria-hidden="true" data-testid="stage-eq">
      {#each { length: BARS }, i}<i style:transform={heights ? `scaleY(${heights[i].toFixed(3)})` : null}></i>{/each}
    </div>
    {#if song?.art}<img class="art" class:art-paused={paused} src={song.art} alt="" width="56" height="56" data-testid="stage-art" />{/if}
    <div class="who">
      {#if np && owner}
        {@const title = song?.title ?? np.title}
        <p class="title" data-testid="stage-label" title={title}><bdi>{title}</bdi></p>
        <p class="owner muted" data-testid="stage-owner"><Icon name={np.sourceKind} size={14} /><span class="trunc">{#if song?.artist}<bdi data-testid="stage-artist">{song.artist}</bdi>{" · "}{/if}<span class="owner-alien"><Avatar avatar={owner.avatar} size={16} seed={owner.idx} /></span><bdi>{owner.name}</bdi>{#if mineOnStage}{" (you)"}{/if}</span></p>
      {:else}
        <p class="title idle-text">Nothing on stage</p>
        <p class="owner muted" data-testid={note ? "stage-queue-note" : null}>{note ?? "Share some audio, or take the stage from a member's source."}</p>
      {/if}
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
  .stage { padding: 16px 18px; display: flex; flex-direction: column; gap: 12px; background: var(--surface); }
  .stage[data-state="playing"] { border-color: var(--accent); background: linear-gradient(var(--surface), var(--surface)) padding-box, var(--live) border-box; border: 1px solid transparent; }
  .top { display: flex; align-items: center; justify-content: space-between; gap: 8px 12px; flex-wrap: wrap; min-height: 20px; }
  .listen { display: inline-flex; align-items: center; gap: 8px; }
  .lab { font-size: 12px; }
  .row { display: flex; align-items: center; gap: 18px; }
  .who { flex: 1; min-width: 0; }
  .title { font-size: 22px; font-weight: 700; letter-spacing: -0.01em; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .idle-text { color: var(--muted); }
  .art { width: 56px; height: 56px; flex: none; border-radius: var(--radius-sm); object-fit: cover; background: var(--surface-2); }
  .owner { display: flex; align-items: center; gap: 6px; margin-top: 2px; }
  .owner :global(svg) { flex: none; }
  .side { flex: none; display: flex; flex-direction: column; align-items: flex-end; gap: 2px; }
  .owner-alien { display: inline-block; vertical-align: -3px; margin-right: 4px; }
  .state { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; font-weight: 600; color: var(--muted); }
  .state.live { color: var(--green-text); }
  .hint { font-size: 13px; }

  /* Idle: short gray bars. Playing: full-height bars scaled to the stage's levels about 30 times a
     second; the short transition smooths the steps between frames, and reduced motion drops it. */
  .eq { display: flex; align-items: flex-end; gap: 4px; height: 56px; width: 76px; flex: none; }
  .eq i { flex: 1; height: 12%; border-radius: 3px; background: var(--border); transform-origin: bottom; }
  .eq.on i { background: var(--live); height: 100%; transition: transform 70ms linear; }
  .eq.on.tinted i { background: linear-gradient(0deg, hsl(var(--eq-hue) 70% 45%), hsl(calc(var(--eq-hue) + 30) 85% 62%)); }
</style>
