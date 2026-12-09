<script lang="ts">
  // One speech bubble as the room draws it, over an alien, in the temperament sheet and in the say
  // box's menu. The feeling owns the border, the badge, the type and the way it enters; the text
  // stays --text on --surface. The member's tint (a finish and a color) goes around or across the
  // bubble and never replaces the feeling's color. A plain bubble has a muted border, and a quip or
  // an answer (`auto`) keeps its dashed border and italics under every feeling. With reduced
  // motion nothing moves and each feeling keeps its still look: type, tilt and corners.
  import type { HTMLAttributes } from "svelte/elements";
  import FeelGlyph from "./FeelGlyph.svelte";
  import { feelingInfo, type FeelingName, type Finish, type TintColor } from "./feelings";

  interface Props extends HTMLAttributes<HTMLParagraphElement> {
    text: string;
    feeling?: FeelingName;
    /** The alien's own quip or answer: a dashed border and italics. */
    auto?: boolean;
    finish?: Finish;
    color?: TintColor;
    /** The `#rrggbb` of the member's alien's skin, for the tint color "alien". */
    skin?: string;
    /** Holds its still look, as a specimen does: no entry motion, no float. */
    still?: boolean;
  }
  let { text, feeling = "plain", auto = false, finish = "none", color = "alien", skin = "#a3e635", still = false, ...rest }: Props = $props();
  const glyph = $derived(feelingInfo(feeling).glyph);
</script>

<p
  {...rest}
  class="bubble"
  class:auto
  data-feeling={feeling}
  data-finish={finish}
  data-tint={color}
  data-still={still || undefined}
  style:--skin={skin}
>
  {#if glyph}<span class="mark" aria-hidden="true"><FeelGlyph {feeling} size={11} /></span>{/if}
  <!-- Four lines hold 40 wide emoji; marks stacked past the line box stay inside the bubble. -->
  <span class="words"><bdi>{text}</bdi></span>
  {#if feeling === "excited"}<i class="spark a" aria-hidden="true">✦</i><i class="spark b" aria-hidden="true">✦</i>{/if}
</p>

<style>
  .bubble {
    --hue: var(--muted); --line: var(--muted); --r: 12px; --rbl: 3px;
    --alien-tint: var(--skin);
    position: relative; margin: 0; width: max-content; max-width: 200px; padding: 5px 9px;
    font: 500 12.5px/1.3 var(--font); overflow-wrap: anywhere;
    color: var(--text); background: var(--surface); border: 1.5px solid var(--line);
    border-radius: var(--r) var(--r) var(--r) var(--rbl); box-shadow: var(--shadow);
    pointer-events: none; transform-origin: 0 100%; animation: in-plain 180ms ease-out;
  }
  :global(:root[data-theme="light"]) .bubble { --alien-tint: color-mix(in srgb, var(--skin) 55%, #1e1433); }
  .words { display: block; max-height: calc(4 * 1.3em); overflow: hidden; }
  .bubble.auto { border-style: dashed; font-style: italic; }
  .mark {
    position: absolute; top: -9px; right: -9px; display: grid; place-items: center; width: 19px; height: 19px;
    border-radius: 50%; color: var(--hue); background: var(--surface); border: 1.5px solid var(--hue); font-style: normal;
  }
  .spark { position: absolute; color: var(--hue); font-size: 11px; font-style: normal; line-height: 1; }
  .spark.a { top: -10px; left: -8px; }
  .spark.b { bottom: 1px; right: -13px; font-size: 9px; }

  /* The feelings: the color on the border and badge, then the type and shape. */
  .bubble:not([data-feeling="plain"]) { --line: var(--hue); }
  .bubble[data-feeling="excited"] {
    --hue: var(--f-excited); font-weight: 800; font-size: 13.5px; letter-spacing: 0.005em;
    animation: in-pop 480ms cubic-bezier(0.34, 1.7, 0.5, 1), hop 340ms ease-in-out 520ms 2;
  }
  .bubble[data-feeling="chill"] {
    --hue: var(--f-chill); --r: 20px; padding-inline: 12px; font-weight: 400; letter-spacing: 0.01em;
    font-family: ui-rounded, "SF Pro Rounded", "Arial Rounded MT Bold", Nunito, Quicksand, var(--font);
    animation: in-drift 1s ease-out, float 3.4s ease-in-out 1s infinite;
  }
  .bubble[data-feeling="smug"] {
    --hue: var(--f-smug); font-weight: 600; letter-spacing: 0.02em; rotate: 2.5deg;
    font-family: ui-serif, "New York", Georgia, "Iowan Old Style", Cambria, "Times New Roman", serif;
    animation: in-lean 650ms cubic-bezier(0.2, 0.9, 0.3, 1.3);
  }
  .bubble[data-feeling="confused"] {
    --hue: var(--f-confused); --r: 3px; font-weight: 600; rotate: -2deg;
    animation: in-wobble 700ms ease-out;
  }
  .bubble[data-feeling="wholesome"] {
    --hue: var(--f-wholesome); --r: 18px; font-weight: 600;
    font-family: ui-rounded, "SF Pro Rounded", "Arial Rounded MT Bold", Nunito, Quicksand, var(--font);
    animation: in-plain 180ms ease-out, beat 900ms ease-in-out 200ms 2;
  }
  .bubble[data-feeling="weird"] { --hue: var(--f-weird); font-family: var(--mono); font-weight: 500; font-size: 12px; animation: in-glitch 360ms steps(1, end); }
  .bubble[data-feeling="weird"] .words { transform: skewX(-6deg); }
  .bubble[data-feeling="excited"] .spark { animation: twinkle 0.6s ease-in-out infinite alternate; }

  /* The tint: outside the border, or a faint sheen across the fill, in the member's color. */
  .bubble[data-tint="alien"] { --tint: var(--alien-tint); --paint: var(--alien-tint); }
  .bubble[data-tint="lemon"] { --tint: var(--t-lemon); --paint: var(--t-lemon); }
  .bubble[data-tint="cyan"] { --tint: var(--t-cyan); --paint: var(--t-cyan); }
  .bubble[data-tint="pink"] { --tint: var(--t-pink); --paint: var(--t-pink); }
  .bubble[data-tint="lime"] { --tint: var(--t-lime); --paint: var(--t-lime); }
  .bubble[data-tint="white"] { --tint: var(--t-white); --paint: var(--t-white); }
  .bubble[data-tint="rainbow"] { --tint: var(--t-rainbow-mid); --paint: conic-gradient(from 20deg, var(--t-rainbow)); }
  .bubble[data-finish="outline"]::before {
    content: ""; position: absolute; inset: -6px; padding: 2px; pointer-events: none; background: var(--paint);
    border-radius: calc(var(--r) + 5px) calc(var(--r) + 5px) calc(var(--r) + 5px) calc(var(--rbl) + 5px);
    -webkit-mask: linear-gradient(#000 0 0) content-box, linear-gradient(#000 0 0); -webkit-mask-composite: xor;
    mask: linear-gradient(#000 0 0) content-box, linear-gradient(#000 0 0); mask-composite: exclude;
  }
  .bubble[data-finish="glow"] { box-shadow: var(--shadow), 0 0 13px 2px color-mix(in srgb, var(--tint) 50%, transparent); }
  .bubble[data-finish="glow"][data-tint="rainbow"] {
    box-shadow: var(--shadow), -8px -3px 15px 0 color-mix(in srgb, #f87171 60%, transparent),
      8px -3px 15px 0 color-mix(in srgb, #60a5fa 60%, transparent), 0 7px 15px 0 color-mix(in srgb, #fde047 55%, transparent);
  }
  .bubble[data-finish="shine"] { isolation: isolate; }
  .bubble[data-finish="shine"]::before {
    content: ""; position: absolute; inset: 0; z-index: -1; border-radius: inherit; pointer-events: none;
    background: linear-gradient(112deg, transparent 38%, color-mix(in srgb, var(--tint) var(--sheen-tint), #fff) 50%, transparent 62%) 14% 0 / 120px 100% no-repeat;
    opacity: var(--sheen-a); animation: sweep 1.1s ease-in-out 0.2s both;
  }
  .bubble[data-finish="shine"][data-tint="rainbow"]::before {
    background-image: linear-gradient(112deg, transparent 38%, #fca5a5 44%, #fde68a 48%, #86efac 52%, #93c5fd 56%, transparent 62%);
  }

  @keyframes in-plain { from { opacity: 0; transform: translateY(4px) scale(0.92); } }
  @keyframes in-pop { 0% { opacity: 0; transform: scale(0.4); } 60% { opacity: 1; transform: scale(1.14); } }
  @keyframes hop { 50% { transform: translateY(-5px); } }
  @keyframes in-drift { from { opacity: 0; transform: translateY(9px); } }
  @keyframes float { 50% { transform: translateY(-3px); } }
  @keyframes in-lean { from { opacity: 0; transform: translateX(-16px) rotate(-9deg); } 70% { opacity: 1; transform: translateX(2px) rotate(2deg); } }
  @keyframes in-wobble {
    0% { opacity: 0; transform: rotate(-10deg) scale(0.9); } 30% { opacity: 1; transform: rotate(7deg); }
    55% { transform: rotate(-5deg); } 80% { transform: rotate(3deg); }
  }
  @keyframes beat { 20% { transform: scale(1.09); } 40% { transform: scale(1); } 60% { transform: scale(1.05); } }
  @keyframes in-glitch {
    0% { opacity: 0; transform: translateX(-4px); } 20% { opacity: 1; transform: translateX(5px) skewX(8deg); }
    40% { transform: translateX(-3px); } 60% { opacity: 0.4; transform: translateX(2px); } 80% { opacity: 1; transform: translateX(-1px) skewX(-5deg); }
  }
  @keyframes twinkle { to { opacity: 0.35; transform: scale(0.7) rotate(20deg); } }
  @keyframes sweep { from { background-position: -130px 0; } }

  /* Reduced motion keeps each feeling's still look and nothing else. */
  :global(:root[data-motion="reduce"]) .bubble, :global(:root[data-motion="reduce"]) .bubble::before,
  :global(:root[data-motion="reduce"]) .spark,
  .bubble[data-still], .bubble[data-still]::before, .bubble[data-still] .spark { animation: none !important; }
</style>
