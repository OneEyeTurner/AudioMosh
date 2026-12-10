<script lang="ts">
  // A member's alien at work in a menu: it hovers at `at` and scans the control's edge with a cyan
  // cone, a sweeping line, circuit traces and blinking nodes. Cyan, so it never reads as a shot. A
  // friend's alien in the room and your own over your open menu both draw with it, in fixed viewport
  // pixels. The motion is CSS: with reduced motion the global rule stops it, and what stays is the
  // still scan the base styles draw.
  import type { Look } from "./look";
  import type { Pt } from "./lasers";
  import { vars } from "./actions";
  import Avatar from "./Avatar.svelte";

  interface Props {
    look: Look;
    seed: number;
    /** The alien's middle. */
    at: Pt;
    /** The level edge it scans, or null while it flies. */
    edge: { x1: number; x2: number; y: number } | null;
    /** "bo" and "Library" under or over a friend's alien. None over your own menu. */
    tag?: { name: string; menu: string } | null;
    /** A friend's alien out at work: their lasers start here while it is. */
    member?: number;
    /** Under the room page, as the saucers are with "Keep aliens off the controls". */
    under?: boolean;
  }
  let { look, seed, at, edge, tag = null, member, under = false }: Props = $props();
  const uid = $props.id();

  const SIZE = 34;
  // Above the edge the cone points down from the alien's feet, below it up from its head.
  const down = $derived(!edge || edge.y >= at.y);
  const ay = $derived(at.y + (down ? 1 : -1) * (SIZE / 2 - 2));
  const cone = $derived(edge ? `${at.x - 8},${ay} ${at.x + 8},${ay} ${edge.x2},${edge.y} ${edge.x1},${edge.y}` : "");
  const left = $derived(edge ? Math.min(edge.x1, at.x - 8) : 0);
  const width = $derived(edge ? Math.max(edge.x2, at.x + 8) - left : 0);
  // Into the control: away from the alien.
  const dy = $derived(down ? 1 : -1);
  const traces = $derived(
    edge
      ? ([[-1, 0.2], [1, 0.55], [1, 0.85]] as const).map(([dir, f], i) => {
          const sx = edge.x1 + (edge.x2 - edge.x1) * f;
          const len = 12 + i * 6;
          const y1 = edge.y + dy * (5 + i * 2);
          const y2 = edge.y + dy * (10 + i * 3);
          return { d: `M${sx} ${edge.y}V${y1}H${sx + dir * len}V${y2}`, start: { x: sx, y: edge.y }, end: { x: sx + dir * len, y: y2 } };
        })
      : [],
  );
  // A tag near a side of the window lines up with the alien's outer edge, so it stays in view.
  let windowWidth = $state(innerWidth);
  const near = $derived(at.x < 90 ? "start" : at.x > windowWidth - 90 ? "end" : null);
  const glyphs = $derived(edge ? [0.25, 0.5, 0.75].map((f, i) => ({ x: edge.x1 + (edge.x2 - edge.x1) * f, ch: i % 2 ? "1" : "0" })) : []);
</script>

<svelte:window bind:innerWidth={windowWidth} />

<div class="worker" class:under aria-hidden="true">
  {#if edge}
    <svg class="scan" width="100%" height="100%">
      <defs>
        <linearGradient id="{uid}-cone" gradientUnits="userSpaceOnUse" x1="0" y1={ay} x2="0" y2={edge.y}>
          <stop offset="0" class="stop-tech" stop-opacity="0.1" />
          <stop offset="1" class="stop-tech" stop-opacity="0.42" />
        </linearGradient>
        <clipPath id="{uid}-clip"><polygon points={cone} /></clipPath>
      </defs>
      <polygon points={cone} fill="url(#{uid}-cone)" />
      <g clip-path="url(#{uid}-clip)">
        <rect class="sweep" x={left} y={ay - 1} {width} height="2" use:vars={{ "--h": `${edge.y - ay}px` }} />
      </g>
      <line class="tech" x1={edge.x1} y1={edge.y} x2={edge.x2} y2={edge.y} stroke-width="6" opacity="0.25" />
      <line class="tech" x1={edge.x1} y1={edge.y} x2={edge.x2} y2={edge.y} stroke-width="2" />
      {#each traces as tr, i (i)}
        <path class="tech trace" d={tr.d} stroke-width="1.6" />
        <circle class="f-tech" cx={tr.start.x} cy={tr.start.y} r="2.2" />
        <circle class="tech node n{i}" cx={tr.end.x} cy={tr.end.y} r="2.4" stroke-width="1.5" />
      {/each}
      <circle class="glint" cx={edge.x1} cy={edge.y} r="3.2" stroke-width="2" use:vars={{ "--w": `${edge.x2 - edge.x1}px` }} />
      {#each glyphs as g, i (i)}
        <text class="glyph g{i}" x={g.x} y={edge.y - dy * 4} use:vars={{ "--dx": `${at.x - g.x}px`, "--dy": `${ay - edge.y + dy * 4}px` }}>{g.ch}</text>
      {/each}
    </svg>
  {/if}
  <div
    class="alien"
    class:working={!!edge}
    class:tag-over={!!edge && down}
    class:near-start={near === "start"}
    class:near-end={near === "end"}
    data-alien={member}
    data-presence={member === undefined ? undefined : ""}
    use:vars={{ "--x": `${at.x}px`, "--y": `${at.y}px` }}
  >
    <span class="bob"><span class="disc"><Avatar {look} size={SIZE} {seed} /></span></span>
    {#if tag}<span class="tag"><bdi class="name">{tag.name}</bdi><span class="menu">{tag.menu}</span></span>{/if}
  </div>
</div>

<style>
  .worker { position: fixed; inset: 0; z-index: 5; pointer-events: none; overflow: hidden; }
  /* As `.sky[data-under]`: over the backdrop, under every card, control and line of text. */
  .worker.under { z-index: -1; }
  .scan { position: absolute; inset: 0; overflow: visible; animation: scan-in 300ms ease-out; }
  @keyframes scan-in { from { opacity: 0; } }
  .stop-tech { stop-color: var(--tech); }
  .tech { stroke: var(--tech); fill: none; stroke-linecap: round; stroke-linejoin: round; }
  .f-tech { fill: var(--tech); }

  /* The line that sweeps from the alien to the edge and back. Still, it rests part way. */
  .sweep { fill: var(--tech); opacity: 0.9; transform: translateY(calc(var(--h) * 0.55)); animation: sweep 1.5s ease-in-out infinite alternate; }
  @keyframes sweep { from { transform: translateY(0); } to { transform: translateY(var(--h)); } }
  .trace { stroke-dasharray: 5 4; animation: flow 0.6s linear infinite; }
  @keyframes flow { to { stroke-dashoffset: -9; } }
  .node { fill: var(--surface); animation: blink 1.1s steps(2, jump-none) infinite; }
  .n1 { animation-delay: -0.37s; }
  .n2 { animation-delay: -0.74s; }
  @keyframes blink { 50% { opacity: 0.2; } }
  /* A spark of data that runs along the edge. Still, it rests in the middle. */
  .glint { fill: var(--laser-core); stroke: var(--tech); transform: translateX(calc(var(--w) * 0.5)); animation: glint 1.9s ease-in-out infinite alternate; }
  @keyframes glint { from { transform: translateX(0); } to { transform: translateX(var(--w)); } }
  /* Bits that rise from the control to the alien. Hidden when still. */
  .glyph { fill: var(--tech); font: 700 10px var(--mono); text-anchor: middle; opacity: 0; animation: rise 1.4s linear infinite; }
  .g1 { animation-delay: -0.47s; }
  .g2 { animation-delay: -0.93s; }
  @keyframes rise {
    from { transform: translate(0, 0); opacity: 0.95; }
    to { transform: translate(var(--dx), var(--dy)); opacity: 0; }
  }

  .alien {
    position: absolute; left: 0; top: 0; width: 34px; height: 34px;
    transform: translate(calc(var(--x) - 17px), calc(var(--y) - 17px));
  }
  .bob { display: block; animation: bob 2.4s ease-in-out infinite; }
  @keyframes bob { 50% { transform: translateY(-3px); } }
  .disc { display: block; border-radius: 50%; box-shadow: 0 4px 14px rgba(0, 0, 0, 0.35); transition: box-shadow 300ms ease; }
  .working .disc { box-shadow: 0 0 0 2px var(--tech), 0 0 16px color-mix(in srgb, var(--tech) 55%, transparent); }
  /* The tag sits on the far side from the control, so the cone stays clear. */
  .tag {
    position: absolute; left: 50%; top: calc(100% + 5px); transform: translateX(-50%);
    display: flex; gap: 4px; max-width: 170px; padding: 0 7px; white-space: nowrap;
    font-size: 11px; font-weight: 600; line-height: 18px; color: var(--text);
    background: color-mix(in srgb, var(--surface) 88%, transparent); border: 1px solid var(--tech); border-radius: 999px;
  }
  .tag-over .tag { top: auto; bottom: calc(100% + 5px); }
  .near-start .tag { left: -4px; transform: none; }
  .near-end .tag { left: auto; right: -4px; transform: none; }
  .name { overflow: hidden; text-overflow: ellipsis; min-width: 0; }
  .menu { color: var(--tech); flex: none; }
  .menu::before { content: "· "; color: var(--muted); }
</style>
