<script lang="ts">
  // A member's alien wearing its on-stage mark: the mark's back layer, the alien, then the mark's
  // front layer, each layer an SVG 2.2 times the alien's size centred on it, so a mark never moves
  // the layout. The mark is decoration and hidden from screen readers: the "On stage" chip and the
  // stage card's owner line say who is on stage. With no mark it is the alien alone. A mark on the
  // head takes the place of the alien's own hat or glasses (`wearing`). Inside an SVG, as a
  // saucer's rider, it is drawn in SVG alone (`svg`): WebKit lays out HTML in a foreignObject where
  // it belongs but paints it without the saucer's transforms, apart from its banking, scaling hull.
  import Avatar from "./Avatar.svelte";
  import type { Mood } from "./avatar";
  import type { Look } from "./look";
  import { drawMark } from "./markArt";
  import { moves, wearing, type MarkId } from "./marks";
  import { beat } from "./beat.svelte";

  interface Props {
    /** The alien, as `decode` gives it. */
    look: Look;
    /** The alien's width and height in CSS pixels. */
    size?: number;
    seed?: number;
    mood?: Mood;
    /** How far `dance` sways (see `Avatar.svelte`). */
    sway?: number;
    /** The mark to wear, or null for none. */
    mark: MarkId | null;
    /** The color under the alien. A mark that crosses the alien is cut out of it in this color. */
    ground?: string;
    /** The alien without its backdrop disc, as a saucer's rider (see `Avatar.svelte`). */
    bare?: boolean;
    /** Drawn inside an SVG, at its origin, `size` user units wide: SVG only, no HTML. */
    svg?: boolean;
  }
  let { look, size = 32, seed = 0, mood = "idle", sway = 1, mark, ground = "var(--surface)", bare = false, svg = false }: Props = $props();

  const uid = $props.id();
  const art = $derived(mark ? drawMark(mark, { a: look, size, id: uid }) : null);
  const worn = $derived(wearing(look, mark));
  // The app's CSP drops style attributes, so a drawn element carries its own style in `data-css`,
  // set here through the CSSOM, which the CSP allows, after each new drawing is in the page. The
  // beat values reach a moving mark the same way, on this element.
  let wrap = $state<HTMLElement | SVGGElement>();
  $effect(() => {
    if (wrap && mark && moves(mark)) return beat.show(wrap);
  });
  $effect(() => {
    if (!art || !wrap) return;
    for (const el of wrap.querySelectorAll<SVGElement>("svg.layer [data-css]")) el.style.cssText = el.dataset.css ?? "";
  });
</script>

{#if art && svg}
  <!-- Each layer is 2.2 times the alien, centred on it, as in the HTML form below. -->
  <g
    bind:this={wrap}
    class="mark"
    class:still={beat.still}
    class:drop={beat.dropping}
    style:--ground={ground}
    data-testid="stage-mark"
    data-mark={mark}
    data-still={beat.still ? "" : undefined}
  >
    {#if art.back}<svg class="layer" x={-0.6 * size} y={-0.6 * size} width={2.2 * size} height={2.2 * size} viewBox="-60 -60 220 220" overflow="visible" aria-hidden="true" focusable="false">{@html art.back}</svg>{/if}
    <Avatar look={worn} {size} {seed} {mood} {sway} {bare} />
    {#if art.front}<svg class="layer" x={-0.6 * size} y={-0.6 * size} width={2.2 * size} height={2.2 * size} viewBox="-60 -60 220 220" overflow="visible" aria-hidden="true" focusable="false">{@html art.front}</svg>{/if}
  </g>
{:else if art}
  <span
    bind:this={wrap}
    class="mark"
    class:still={beat.still}
    class:drop={beat.dropping}
    style:--mark-s="{size}px"
    style:--ground={ground}
    data-testid="stage-mark"
    data-mark={mark}
    data-still={beat.still ? "" : undefined}
  >
    {#if art.back}<svg class="layer" viewBox="-60 -60 220 220" aria-hidden="true" focusable="false">{@html art.back}</svg>{/if}
    <span class="alien"><Avatar look={worn} {size} {seed} {mood} {sway} {bare} /></span>
    {#if art.front}<svg class="layer" viewBox="-60 -60 220 220" aria-hidden="true" focusable="false">{@html art.front}</svg>{/if}
  </span>
{:else}
  <Avatar {look} {size} {seed} {mood} {sway} {bare} />
{/if}

<style>
  /* The marks' own colors: the transmission's waves, the stardust and the beam. */
  .mark { --sig: #22d3ee; --dust: #fde68a; --beam: #fde047; }
  span.mark { position: relative; display: inline-block; flex: none; width: var(--mark-s); height: var(--mark-s); vertical-align: middle; }
  :global(:root[data-theme="light"]) .mark { --sig: #0891b2; --dust: #d97706; --beam: #facc15; }
  .alien { position: relative; display: block; }
  span.mark > .layer { position: absolute; left: calc(var(--mark-s) * -0.6); top: calc(var(--mark-s) * -0.6); width: calc(var(--mark-s) * 2.2); height: calc(var(--mark-s) * 2.2); overflow: visible; pointer-events: none; }

  /* `markArt.ts` draws with these classes; `markArt.test.ts` checks each one is here. Whatever
     moves reads the beat values `beat.svelte.ts` writes on this element, by transform and opacity only. */
  /* The accent as text reads it: a named accent on a row of the default ground is under 3:1. */
  .mark :global(.acc) { stroke: var(--accent-text); }
  .mark :global(.cut) { fill: var(--ground); stroke: var(--ground); stroke-linejoin: round; }
  .mark :global(.fb) { transform-box: fill-box; transform-origin: center; }
  .mark :global(.eqb) { transform-box: fill-box; transform-origin: 50% 100%; transform: scaleY(calc(0.22 + var(--v) * 0.78)); }
  .mark :global(.rip) { transform: scale(calc(1 + (1 - var(--mk-k)) * 0.24)); opacity: calc(var(--mk-k) * 0.9); }
  .mark :global(.kick) { opacity: var(--mk-k); }
  .mark :global(.spin) { transform: rotate(calc((var(--mk-sp) * var(--turn) + var(--off)) * -3.6deg)); }
  .mark :global(.neb) { transform: scale(calc(0.86 + var(--mk-e) * 0.34)); opacity: calc(0.42 + var(--mk-e) * 0.5); }
  .mark :global(.neb-turn) { animation: turn 22s linear infinite; }
  .mark :global(.pom) { transform: translateY(calc(var(--mk-k) * -7px)); }
  .mark :global(.tipl) { transform-box: fill-box; transform-origin: 100% 40%; transform: rotate(calc(var(--mk-sw) * 16deg)); }
  .mark :global(.tipr) { transform-box: fill-box; transform-origin: 0% 40%; transform: rotate(calc(var(--mk-sw) * -16deg)); }
  .mark :global(.stick) { transform-box: fill-box; transform-origin: 50% 100%; transform: rotate(calc(var(--mk-wave) * 1deg)); }
  .mark :global(.ufo) { transform: translateY(calc(var(--mk-k) * -4px)); }
  .mark :global(.beamlight) { opacity: calc(0.3 + var(--mk-k) * 0.35); }
  .mark :global(.sd) { animation: rise var(--dur) linear infinite; animation-delay: var(--del); }
  .mark :global(.burst), .mark :global(.conf) { opacity: 0; }
  .mark.drop :global(.burst) { animation: burst 1.2s ease-out; }
  .mark.drop :global(.conf) { animation: conf 1.2s ease-out; }
  .mark :global(.shades) { animation: land 0.75s steps(6, end) both; }
  .mark :global(.glint) { animation: glint 4s ease-in-out infinite; }
  @keyframes turn { to { transform: rotate(360deg); } }
  @keyframes rise {
    0% { transform: translateY(0) scale(0.6); opacity: 0; }
    20%, 80% { opacity: 1; }
    100% { transform: translateY(-58px) scale(1); opacity: 0; }
  }
  @keyframes burst { 0% { opacity: 1; transform: scale(0.6); } 100% { opacity: 0; transform: scale(1.5); } }
  @keyframes conf { 0% { opacity: 1; transform: translate(0, 0) rotate(0); } 100% { opacity: 0; transform: translate(var(--cx), var(--cy)) rotate(200deg); } }
  @keyframes land { from { transform: translateY(-42px); } to { transform: translateY(0); } }
  @keyframes glint { 0%, 70% { transform: translateX(-30px); } 100% { transform: translateX(80px); } }

  /* Still: under reduced motion and on a silent or paused stage, each mark holds its still pose
     from the beat values on this element and runs no animation. The alien keeps its own moods. */
  .still .layer :global(*) { animation: none !important; }
  .still :global(.rip) { opacity: 0.5; transform: scale(1.14); }
  .still :global(.sd) { opacity: 1; transform: translateY(calc(var(--still) * -1px)); }
  .still :global(.glint) { display: none; }
</style>
