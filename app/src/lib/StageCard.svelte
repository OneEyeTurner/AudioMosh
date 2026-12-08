<script lang="ts">
  import { store } from "./store.svelte";
  import { findMember } from "./util";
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
  // "Your audio" marks your own live share On stage, with its song, and you do not hear it through
  // the room. So its bar shows only when the room gives it a control.
  const bar = $derived(!!np && (!(mineOnStage && np.kind === "live") || Object.values(np.can).some(Boolean)));
  const away = $derived(store.listen.kind === "solo");
  // In Queue mode a live share holds the stage while the queue is empty: say so, and that a queued
  // song takes it back.
  const note = $derived(queueNote({ mode: v.mode.kind, onStage: np && owner ? { kind: np.kind, owner: owner.name, mine: mineOnStage } : null, queued: v.queue.length }));
  // A queued track's title is its own; only a live share has a player to show.
  const song = $derived(np?.kind === "live" ? store.songFor(np.key) : undefined);
  // The sharer's player holds the song paused: the card says so instead of Playing.
  const paused = $derived(store.stagePaused);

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
    <div class="eq" class:on={playing} aria-hidden="true">
      <i></i><i></i><i></i><i></i><i></i><i></i><i></i>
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
  {#if np && owner && bar}<StageBar {np} {song} ownerName={owner.name} />{/if}
  {#if np && owner && note}<p class="hint muted" data-testid="stage-queue-note">{note}</p>{/if}
  {#if mineOnStage && np?.kind === "queued" && !away}<p class="hint muted">Your queued track is on stage. You hear it with the same short delay as the rest of the room.</p>{/if}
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

  .eq { display: flex; align-items: flex-end; gap: 4px; height: 56px; width: 76px; flex: none; }
  .eq i { flex: 1; height: 12%; border-radius: 3px; background: var(--border); transform-origin: bottom; }
  .eq.on i { background: var(--live); height: 100%; animation: bounce 0.9s ease-in-out infinite alternate; }
  .eq.on i:nth-child(1) { animation-duration: 0.7s; }
  .eq.on i:nth-child(2) { animation-duration: 1.1s; animation-delay: -0.3s; }
  .eq.on i:nth-child(3) { animation-duration: 0.8s; animation-delay: -0.5s; }
  .eq.on i:nth-child(4) { animation-duration: 1.3s; animation-delay: -0.1s; }
  .eq.on i:nth-child(5) { animation-duration: 0.9s; animation-delay: -0.6s; }
  .eq.on i:nth-child(6) { animation-duration: 1.2s; animation-delay: -0.2s; }
  .eq.on i:nth-child(7) { animation-duration: 0.75s; animation-delay: -0.4s; }
  @keyframes bounce { from { transform: scaleY(0.15); } to { transform: scaleY(1); } }
  :global(:root[data-motion="reduce"]) .eq.on i { transform: scaleY(0.7); }
</style>
