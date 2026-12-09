<script lang="ts">
  import { untrack } from "svelte";
  import { store } from "./store.svelte";
  import { stageLevels } from "./levels.svelte";
  import { BARS, IDLE, barHeights } from "./levels";
  import { STILL, capsFalling, holdPeaks, wavePath } from "./bars";
  import { isVisual, lookOf } from "./visuals.ts";
  import type { KeyView } from "./api";
  import { keyOf } from "./util";
  import LookButton from "./LookButton.svelte";

  // With `seat` the bars are that seat's own: its bands and its sound, no style button, and the
  // plain bars where the look is a visual, since Multi draws no visual. Without one they are the
  // stage's, in the look the settings name.
  let { seat }: { seat?: KeyView } = $props();

  // The bars are DOM, not canvas, so every journey reads their heights the same way.
  const look = $derived.by(() => {
    const l = lookOf(store.settings);
    return seat && isVisual(l) ? "bars" : l;
  });
  const style = $derived(isVisual(look) ? null : look);
  const id = $derived(seat ? keyOf(seat.member, seat.source) : null);
  const showsBars = $derived(style !== null);

  // Nothing asks for levels while a visual shows.
  const root = document.documentElement;
  let reduce = $state(root.dataset.motion === "reduce");
  $effect(() => {
    if (!showsBars) return;
    // `App` sets the motion on the root from Settings and the system.
    const motion = new MutationObserver(() => (reduce = root.dataset.motion === "reduce"));
    motion.observe(root, { attributes: true, attributeFilter: ["data-motion"] });
    reduce = root.dataset.motion === "reduce";
    const release = stageLevels.read();
    return () => {
      release();
      motion.disconnect();
    };
  });

  const sounding = $derived(seat ? store.seatSounding(seat) : stageLevels.sounding);
  const bands = $derived(seat ? stageLevels.bandsOf(seat) : (stageLevels.frame?.bands ?? null));
  // Reduced motion holds the style's own still frame instead of the calm level every style shares.
  const heights = $derived.by(() => {
    if (!style) return null;
    const h = barHeights(sounding, reduce, bands);
    return h && reduce ? [...STILL[style].heights] : h;
  });

  // The caps of the peaks style ride above the bars and fall slowly. A frame moves them, and so does
  // each animation frame while one rides above its bar: a stage that falls silent sends no more frames.
  let caps = $state<number[] | null>(null);
  let capsAt = 0;
  $effect(() => {
    const h = heights;
    if (style !== "peaks" || !h) {
      caps = null;
      return;
    }
    if (reduce) {
      caps = [...(STILL.peaks.peaks ?? h)];
      return;
    }
    let raf = 0;
    const fall = () => {
      const now = performance.now();
      const next = holdPeaks(untrack(() => caps), h, now - capsAt);
      caps = next;
      capsAt = now;
      raf = capsFalling(next, h) ? requestAnimationFrame(fall) : 0;
    };
    fall();
    return () => cancelAnimationFrame(raf);
  });

  // The wave's box. The SVG stretches to the bars' box, so this only fixes the curve's proportions.
  const W = 76;
  const H = 56;
  const curve = $derived(wavePath(heights ?? Array<number>(BARS).fill(IDLE), W, H));
</script>

<div class="stage-bars" class:float={!style} data-testid={id ? `seat-look-${id}` : "stage-look"} data-look={look} data-on={sounding}>
  {#if style}
    <div class="eq" class:on={sounding} data-style={style} aria-hidden="true" data-testid={id ? `seat-eq-${id}` : "stage-eq"}>
      {#if style === "wave"}
        <svg viewBox="0 0 {W} {H}" preserveAspectRatio="none">
          <defs>
            <linearGradient id="wave-ink" x1="0" x2="1" y1="0" y2="0">
              <stop offset="0" style="stop-color: var(--mood-1)" />
              <stop offset="1" style="stop-color: var(--mood-2)" />
            </linearGradient>
          </defs>
          <path class="fill" d="{curve} V{H} H0 Z" fill="url(#wave-ink)" />
          <path class="line" d={curve} fill="none" stroke="url(#wave-ink)" data-testid={id ? `seat-wave-${id}` : "stage-wave"} />
        </svg>
      {:else}
        {#each { length: BARS }, i}<i style:transform={heights ? `scaleY(${heights[i].toFixed(3)})` : null}></i>{/each}
        {#if style === "peaks" && caps}{#each caps as c, i (i)}<b style:left="calc({i} * (100% + 4px) / {BARS})" style:--cap={c.toFixed(3)}></b>{/each}{/if}
      {/if}
    </div>
  {/if}
  {#if !seat}<LookButton />{/if}
</div>

<style>
  /* Under the title and artist, so the title keeps the row's width. A seat's tile and compact row
     set `--bars-h` smaller; 40 px is the stage card's own. */
  .stage-bars { display: flex; align-items: flex-end; gap: 8px; margin-top: var(--bars-gap, 10px); }
  /* Idle: short gray bars. Playing: full-height bars scaled to the stage's levels about 30 times a
     second; the short transition smooths the steps between frames, and reduced motion drops it. In a
     narrow card the bars give up width, down to 64 px, and the style button keeps its own: at the
     narrowest three-column window, 1000 px, the strip has 103 px. */
  .eq { --eq-h: var(--bars-h, 40px); position: relative; display: flex; align-items: flex-end; gap: 4px; height: var(--eq-h); flex: 0 1 132px; min-width: 64px; }
  .eq i { flex: 1; height: 12%; border-radius: 3px; background: var(--border); transform-origin: bottom; }
  .eq.on i { background: linear-gradient(0deg, var(--mood-1), var(--mood-2)); height: 100%; transition: transform 70ms linear; }
  .eq[data-style="mirror"] { align-items: center; }
  .eq[data-style="mirror"] i { transform-origin: center; }
  .eq[data-style="mirror"].on i { background: linear-gradient(180deg, var(--mood-2), var(--mood-1) 50%, var(--mood-2)); }
  /* A cap is a 3 px line over its bar: `left` steps by a bar and its gap, and it rises by its height
     (`--cap`, 0 to 1) with a transform, which moves it without a layout. */
  .eq b { position: absolute; bottom: 0; width: calc((100% - 6 * 4px) / 7); height: 3px; border-radius: 2px; background: var(--mood-2); box-shadow: 0 0 6px var(--mood-2); transform: translateY(calc(-1 * max(0px, var(--cap) * var(--eq-h) - 3px))); transition: transform 70ms linear; }
  .eq svg { width: 100%; height: 100%; overflow: visible; }
  .eq .line { stroke: var(--border); stroke-width: 3; stroke-linecap: round; stroke-linejoin: round; vector-effect: non-scaling-stroke; }
  .eq .fill { fill: var(--border); fill-opacity: 0.35; stroke: none; }
  .eq.on .line { stroke: url(#wave-ink); }
  .eq.on .fill { fill: url(#wave-ink); fill-opacity: 0.3; }
  /* A visual has no bars: its button floats at the row's bottom right (`StageCard` positions the row). */
  .stage-bars.float { position: absolute; right: 0; bottom: 0; margin: 0; }
</style>
