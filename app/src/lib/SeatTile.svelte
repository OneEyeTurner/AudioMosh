<script lang="ts">
  import type { SeatView } from "./api";
  import { store } from "./store.svelte";
  import { findMember, keyOf } from "./util";
  import { decode } from "./look";
  import { iso } from "./notice";
  import { seatLevelNote, seatLevelWhy, setByText } from "./seats";
  import { AIM } from "./lasers";
  import { cubicIn } from "svelte/easing";
  import Icon from "./Icon.svelte";
  import Avatar from "./Avatar.svelte";
  import StageMark from "./StageMark.svelte";
  import StageBar from "./StageBar.svelte";
  import StageBars from "./StageBars.svelte";
  import KindChip from "./KindChip.svelte";
  import FavoriteButton from "./FavoriteButton.svelte";
  import LevelSlider from "./LevelSlider.svelte";

  let { seat, hero, number, cover, compact = false, fresh = false }: { seat: SeatView; hero: boolean; number: number; cover: number; compact?: boolean; fresh?: boolean } = $props();

  const v = $derived(store.view!);
  const id = $derived(keyOf(seat.key.member, seat.key.source));
  const seatTestId = (name: string) => (hero ? name : `${name}-${id}`);
  const owner = $derived(findMember(v, seat.key.member));
  const setBy = $derived(seat.setBy === null ? undefined : findMember(v, seat.setBy));
  const mine = $derived(seat.role === "owner");
  const ownLive = $derived(mine && seat.kind === "live");
  const song = $derived(seat.kind === "live" ? store.songFor(seat.key) : undefined);
  const title = $derived(song?.title ?? seat.title);
  const playing = $derived(store.seatPlaying(seat.key));
  const paused = $derived(store.seatPaused(seat.key));
  const shown = $derived(store.seatDraft[id] ?? seat.level);
  // A tile shrinks out in 180 ms, as it grew in. The hero, and any seat under reduced motion, goes at once.
  // It reads the class it was drawn with: by the time it leaves, `hero` already follows the seats left.
  const shrink = (node: Element) => ({
    duration: node.classList.contains("hero") || document.documentElement.dataset.motion === "reduce" ? 0 : 180,
    easing: cubicIn,
    css: (t: number) => `transform: scale(${0.94 + 0.06 * t}); opacity: ${t}`,
  });
  const note = $derived(seatLevelNote(ownLive));
  // The song the heart favorites: the seat's own, so every seat with one shows its heart.
  const favSong = $derived(store.songOf(seat));
</script>

{#snippet leave()}
  {#if seat.canLeave}
    <button class="btn btn-sm leave" data-testid={seatTestId("seat-leave")} aria-label={mine ? `Leave the stage with ${title}` : `Take ${owner?.name} off the stage`} onclick={() => void store.leaveStage(seat.key)}><Icon name="leave" size={14} />{mine ? "Leave" : "Take off"}</button>
  {/if}
{/snippet}

<!-- The root is not inside a block of its own, so `out:shrink`, a local transition, plays when the
     card drops the seat and not when the whole stage goes. -->
<div class={["seat", hero ? "hero" : "tile", compact && "compact", mine && "mine", fresh && "fresh", !owner && "ghost"]} out:shrink data-testid={`seat-${id}`} data-seat={number} data-aim={AIM.seat(seat.key.member, seat.key.source)}>
  {#if owner}
    <span class="seatno num" aria-hidden="true">{number}</span>
    <div class="row">
      {#if song?.art}
        <div class="art-glow" style:--cover="{cover}px"><img class="art" class:art-paused={paused} src={song.art} alt="" width={cover} height={cover} data-testid={seatTestId("stage-art")} /></div>
      {:else}
        <div class="alien-cover" style:--cover="{cover}px"><Avatar look={decode(owner.look, owner.avatar)} size={cover} seed={owner.idx} /></div>
      {/if}
      <div class="who">
        <p class="title" data-testid={seatTestId("stage-label")} title={title}><bdi>{title}</bdi></p>
        <p class="owner muted" data-testid={seatTestId("stage-owner")}><Icon name={seat.sourceKind} size={14} /><span class="trunc">{#if song?.artist}<bdi data-testid={seatTestId("stage-artist")}>{song.artist}</bdi>{" · "}{/if}<span class="owner-alien"><StageMark look={decode(owner.look, owner.avatar)} size={16} seed={owner.idx} mark={store.stageMarkOf(owner)} /></span><bdi>{owner.name}</bdi>{#if mine}{" (you)"}{/if}</span></p>
        <div class="under">
          <StageBars seat={seat.key} />
          {#if !hero}<FavoriteButton song={favSong} testid={seatTestId("stage-favorite")} />{/if}
        </div>
      </div>
      {#if hero}
        <div class="side">
          {#if paused}
            <span class="chip chip-paused" data-testid={seatTestId("stage-state")}>Paused</span>
          {:else}
            <span class="state num" class:live={playing} data-testid={seatTestId("stage-state")}>
              {#if playing}<i class="dot live"></i>Playing{:else}Idle{/if}
            </span>
          {/if}
          <FavoriteButton song={favSong} testid={seatTestId("stage-favorite")} />
        </div>
      {/if}
      {#if compact}
        <KindChip live={seat.kind === "live"} ownerName={owner.name} />
        {@render leave()}
      {/if}
    </div>
    <StageBar np={seat} {song} ownerName={owner.name} {compact} />
    <div class="lvl" title={seat.canLevel ? undefined : seatLevelWhy(iso(owner.name))}>
      <span class="lvlhead" title={compact ? note : undefined}>
        <Icon name="users" size={13} /><b>Seat level</b><span class={["muted", compact && "sr-only"]}>· {note}</span>
        {#if !compact}{@render leave()}{/if}
      </span>
      <LevelSlider
        tone="shared"
        value={shown}
        max={100}
        disabled={!seat.canLevel}
        label={`Seat level for ${owner.name}, ${title}`}
        valuetext={`${shown}%, ${note}`}
        testid={seatTestId("seat-level")}
        oninput={(l) => store.dragSeatLevel(seat.key, l)}
        onchange={(l) => store.releaseSeatLevel(seat.key, l)}
      />
      {#if setBy}<span class="by" data-testid={seatTestId("seat-set-by")}>{setByText(setBy.name)}</span>{/if}
    </div>
  {/if}
</div>

<style>
  .seat { display: flex; flex-direction: column; gap: 12px; min-width: 0; position: relative; }
  .tile { gap: 8px; padding: 10px; border: 1px solid var(--border); border-radius: 12px; background: var(--surface-2); }
  .tile.mine { border-color: var(--accent); }
  .ghost { display: none; }
  .tile.fresh { animation: grow 0.18s ease-out; }
  :global(:root[data-motion="reduce"]) .tile.fresh { animation: flash 1.5s linear; }
  @keyframes grow { from { transform: scale(0.94); opacity: 0; } }
  @keyframes flash { 0%, 99% { outline: 2px solid var(--accent); outline-offset: 2px; } 100% { outline: 0 solid transparent; } }
  .seatno { position: absolute; top: 8px; right: 10px; font-size: 11px; color: var(--muted); }
  .row { display: flex; align-items: center; gap: 18px; min-width: 0; }
  .tile .row { gap: 10px; }
  .tile { --bars-h: 28px; --bars-gap: 6px; --fav-size: 28px; --fav-icon: 18px; }
  .compact { --bars-h: 18px; --bars-gap: 4px; --fav-size: 22px; --fav-icon: 16px; }
  /* The heart of a tile sits beside the bars, under the title, so the title keeps the row's width. */
  .under { display: flex; align-items: flex-end; justify-content: space-between; gap: 8px; min-width: 0; }
  .who { flex: 1; min-width: 0; }
  .title { font-size: 22px; font-weight: 700; letter-spacing: -0.01em; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tile .title { font-size: 16px; }
  .tile .owner { font-size: 12px; }
  .art-glow, .alien-cover { position: relative; flex: none; width: var(--cover); height: var(--cover); }
  .art { position: relative; display: block; width: var(--cover); height: var(--cover); border-radius: var(--radius); object-fit: cover; background: var(--row); box-shadow: var(--art-shadow); }
  .tile .art { border-radius: 10px; }
  .alien-cover { border-radius: var(--radius); overflow: hidden; display: grid; place-items: center; background: var(--surface-2); }
  .owner { display: flex; align-items: center; gap: 6px; margin-top: 2px; min-width: 0; }
  .owner :global(svg) { flex: none; }
  .side { flex: none; display: flex; flex-direction: column; align-items: flex-end; gap: 2px; }
  .owner-alien { display: inline-block; vertical-align: -3px; margin-right: 4px; }
  /* The owner's on-stage mark reaches about 10 px past its 16 px alien, as on the stage card: the
     truncating line gets that much room on the sides the mark can reach. */
  .owner .trunc { padding: 10px 0 10px 10px; margin: -10px 0 -10px -10px; }
  .state { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; font-weight: 600; color: var(--muted); }
  .state.live { color: var(--green-text); }
  .lvl { display: flex; flex-direction: column; gap: 3px; min-width: 0; }
  .compact { gap: 6px; padding: 8px 10px; }
  .compact .row { gap: 10px; }
  .compact .title { font-size: 15px; }
  .compact .seatno { top: 4px; left: 4px; right: auto; display: grid; place-items: center; width: 16px; height: 16px; border-radius: 50%; background: var(--surface); border: 1px solid var(--border); z-index: 1; }
  .compact .lvl { flex-direction: row; align-items: center; gap: 8px; }
  .compact .lvlhead { flex: none; }
  .compact .by { flex: none; max-width: 30%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .compact .lvl :global(.level) { min-width: 96px; }
  .compact .leave { flex: none; }
  .lvlhead { display: flex; align-items: center; gap: 5px; font-size: 11px; font-weight: 600; color: var(--cyan); min-width: 0; }
  .lvlhead .muted { font-weight: 400; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .lvlhead .leave { margin-left: auto; flex: none; }
  .by { color: var(--amber-text); font-size: 11px; }
</style>
