<script lang="ts">
  import type { SeatView } from "./api";
  import { store } from "./store.svelte";
  import { findMember, keyOf } from "./util";
  import { iso } from "./notice";
  import { seatLevelNote, seatLevelWhy, setByText } from "./seats";
  import Icon from "./Icon.svelte";
  import Avatar from "./Avatar.svelte";
  import StageBar from "./StageBar.svelte";
  import StageBars from "./StageBars.svelte";
  import KindChip from "./KindChip.svelte";
  import FavoriteButton from "./FavoriteButton.svelte";
  import LevelSlider from "./LevelSlider.svelte";

  // One stream on stage. `hero` is today's stage card: a cover beside the title, the bars and the
  // state. A tile in Multi is the same in less room. `multi` adds the seat's level and Leave.
  // Outside Multi it is today's card as it was, and `testid` keeps each handle the page has always had.
  // `compact`: one short row for a narrow card. The chip and Leave join the title's row, and the
  // seat level is one line under it.
  let { seat, hero, multi, number, cover, compact = false, fresh = false }: { seat: SeatView; hero: boolean; multi: boolean; number: number; cover: number; compact?: boolean; fresh?: boolean } = $props();

  const v = $derived(store.view!);
  const id = $derived(keyOf(seat.key.member, seat.key.source));
  // A tile's handles carry its seat. The one stage card keeps the plain ones.
  const tid = (name: string) => (hero ? name : `${name}-${id}`);
  const owner = $derived(findMember(v, seat.key.member));
  const setBy = $derived(seat.setBy === null ? undefined : findMember(v, seat.setBy));
  const mine = $derived(seat.role === "owner");
  const ownLive = $derived(mine && seat.kind === "live");
  // A queued track's title is its own; only a live share has a player to show.
  const song = $derived(seat.kind === "live" ? store.songFor(seat.key) : undefined);
  const title = $derived(song?.title ?? seat.title);
  const playing = $derived(store.seatPlaying(seat.key));
  const paused = $derived(store.seatPaused(seat.key));
  const shown = $derived(store.seatDraft[id] ?? seat.level);
  const note = $derived(seatLevelNote(ownLive));
  // The first seat holds the favorite heart, which keeps one song.
  const first = $derived(v.stage !== null && v.stage.member === seat.key.member && v.stage.source === seat.key.source);
</script>

{#snippet leave()}
  {#if seat.canLeave}
    <button class="btn btn-sm leave" data-testid={tid("seat-leave")} aria-label={mine ? `Leave the stage with ${title}` : `Take ${owner?.name} off the stage`} onclick={() => void store.leaveStage(seat.key)}><Icon name="leave" size={14} />{mine ? "Leave" : "Take off"}</button>
  {/if}
{/snippet}

{#if owner}
  <div class={["seat", hero ? "hero" : "tile", multi && "multi", compact && "compact", mine && "mine", fresh && "fresh"]} data-testid={multi ? `seat-${id}` : undefined} data-seat={number}>
    {#if multi}<span class="seatno num" aria-hidden="true">{number}</span>{/if}
    <div class="row">
      {#if song?.art}
        <div class="art-glow" style:--cover="{cover}px"><img class="art" class:art-paused={paused} src={song.art} alt="" width={cover} height={cover} data-testid={tid("stage-art")} /></div>
      {:else if multi}
        <div class="alien-cover" style:--cover="{cover}px"><Avatar avatar={owner.avatar} size={cover} seed={owner.idx} /></div>
      {/if}
      <div class="who">
        <p class="title" data-testid={tid("stage-label")} title={title}><bdi>{title}</bdi></p>
        <p class="owner muted" data-testid={tid("stage-owner")}><Icon name={seat.sourceKind} size={14} /><span class="trunc">{#if song?.artist}<bdi data-testid={tid("stage-artist")}>{song.artist}</bdi>{" · "}{/if}<span class="owner-alien"><Avatar avatar={owner.avatar} size={16} seed={owner.idx} /></span><bdi>{owner.name}</bdi>{#if mine}{" (you)"}{/if}</span></p>
        {#if hero}<StageBars sounding={playing && !paused} />{/if}
      </div>
      {#if hero}
        <!-- The heart sits under the state, so the title keeps its width. -->
        <div class="side">
          {#if paused}
            <span class="chip chip-paused" data-testid={tid("stage-state")}>Paused</span>
          {:else}
            <span class="state num" class:live={playing} data-testid={tid("stage-state")}>
              {#if playing}<i class="dot live"></i>Playing{:else}Idle{/if}
            </span>
          {/if}
          {#if first}<FavoriteButton />{/if}
        </div>
      {/if}
      {#if compact}
        <KindChip live={seat.kind === "live"} ownerName={owner.name} />
        {@render leave()}
      {/if}
    </div>
    <StageBar np={seat} {song} ownerName={owner.name} {compact} />
    {#if multi}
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
          testid={tid("seat-level")}
          oninput={(l) => store.dragSeatLevel(seat.key, l)}
          onchange={(l) => store.releaseSeatLevel(seat.key, l)}
        />
        {#if setBy}<span class="by" data-testid={tid("seat-set-by")}>{setByText(setBy.name)}</span>{/if}
      </div>
    {/if}
  </div>
{/if}

<style>
  .seat { display: flex; flex-direction: column; gap: 12px; min-width: 0; position: relative; }
  .tile { gap: 8px; padding: 10px; border: 1px solid var(--border); border-radius: 12px; background: var(--surface-2); }
  .tile.mine { border-color: var(--accent); }
  .tile.fresh { animation: grow 0.18s ease-out; }
  /* With reduced motion the tile is there at once, and an outline marks it for 1.5 s. */
  :global(:root[data-motion="reduce"]) .tile.fresh { animation: flash 1.5s linear; }
  @keyframes grow { from { transform: scale(0.94); opacity: 0; } }
  @keyframes flash { 0%, 99% { outline: 2px solid var(--accent); outline-offset: 2px; } 100% { outline: 0 solid transparent; } }
  .seatno { position: absolute; top: 8px; right: 10px; font-size: 11px; color: var(--muted); }
  .row { display: flex; align-items: center; gap: 18px; min-width: 0; }
  .tile .row { gap: 10px; }
  .who { flex: 1; min-width: 0; }
  .title { font-size: 22px; font-weight: 700; letter-spacing: -0.01em; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tile .title { font-size: 16px; }
  .tile .owner { font-size: 12px; }
  /* The wrapper holds the art's place while the image loads. The art floats on the ground. */
  .art-glow, .alien-cover { position: relative; flex: none; width: var(--cover); height: var(--cover); }
  .art { position: relative; display: block; width: var(--cover); height: var(--cover); border-radius: var(--radius); object-fit: cover; background: var(--row); box-shadow: var(--art-shadow); }
  .tile .art { border-radius: 10px; }
  .alien-cover { border-radius: var(--radius); overflow: hidden; display: grid; place-items: center; background: var(--surface-2); }
  .owner { display: flex; align-items: center; gap: 6px; margin-top: 2px; min-width: 0; }
  .owner :global(svg) { flex: none; }
  .side { flex: none; display: flex; flex-direction: column; align-items: flex-end; gap: 2px; }
  .owner-alien { display: inline-block; vertical-align: -3px; margin-right: 4px; }
  .state { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; font-weight: 600; color: var(--muted); }
  .state.live { color: var(--green-text); }
  .lvl { display: flex; flex-direction: column; gap: 3px; min-width: 0; }
  .compact { gap: 6px; padding: 8px 10px; }
  .compact .row { gap: 10px; }
  .compact .title { font-size: 15px; }
  /* The number marks the cover's corner, where the Leave button would sit if it stood at the right. */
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
