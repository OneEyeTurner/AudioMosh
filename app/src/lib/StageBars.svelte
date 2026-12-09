<script lang="ts">
  import { untrack } from "svelte";
  import { store } from "./store.svelte";
  import { stageLevels } from "./levels.svelte";
  import { BARS, IDLE, barHeights } from "./levels";
  import { STILL, capsFalling, holdPeaks, wavePath } from "./bars";
  import { LOOK_LABEL, isVisual, lookOf, lookPatch, nextLook } from "./visuals.ts";

  // The button that picks the card's look, and the four bar styles. The canvas visuals are drawn by
  // `StageVisual`, which `StageCard` mounts; this component draws the bars in the DOM, so every
  // journey reads their heights the same way.
  const look = $derived(lookOf(store.settings));
  // The bar style, or null while a visual is the look.
  const style = $derived(isVisual(look) ? null : look);
  const showsBars = $derived(style !== null);

  // The bars follow the stage's band levels. `stageLevels` asks the backend for them while the
  // stage plays, the window shows, motion is allowed and Settings does not cover the room, and
  // drops each frame that arrives after it stopped asking. Nothing asks while a visual shows.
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

  // Whether the stage sounds: it plays and its share is not paused. A paused share may still send
  // silence, so its bars rest, as on an empty stage.
  const sounding = $derived(stageLevels.sounding);
  const label = $derived(`Stage visual: ${LOOK_LABEL[look]}`);
  // Reduced motion holds the style's own still frame instead of the calm level every style shares.
  const heights = $derived.by(() => {
    if (!style) return null;
    const h = barHeights(sounding, reduce, stageLevels.frame?.bands ?? null);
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

<div class="stage-bars" class:float={!style} data-testid="stage-look" data-look={look} data-on={sounding}>
  {#if style}
    <div class="eq" class:on={sounding} data-style={style} aria-hidden="true" data-testid="stage-eq">
      {#if style === "wave"}
        <svg viewBox="0 0 {W} {H}" preserveAspectRatio="none">
          <defs>
            <linearGradient id="wave-ink" x1="0" x2="1" y1="0" y2="0">
              <stop offset="0" style="stop-color: var(--mood-1)" />
              <stop offset="1" style="stop-color: var(--mood-2)" />
            </linearGradient>
          </defs>
          <path class="fill" d="{curve} V{H} H0 Z" fill="url(#wave-ink)" />
          <path class="line" d={curve} fill="none" stroke="url(#wave-ink)" data-testid="stage-wave" />
        </svg>
      {:else}
        {#each { length: BARS }, i}<i style:transform={heights ? `scaleY(${heights[i].toFixed(3)})` : null}></i>{/each}
        {#if style === "peaks" && caps}{#each caps as c, i (i)}<b style:left="calc({i} * (100% + 4px) / {BARS})" style:--cap={c.toFixed(3)}></b>{/each}{/if}
      {/if}
    </div>
  {/if}
  <button type="button" class="icon-btn style-btn" aria-label={label} title="{label}. Press for the next one." data-testid="stage-bars-style" onclick={() => void store.saveSettings(lookPatch(nextLook(look)))}>
    <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true">
      {#if style === "bars"}<path d="M3 13V8 M8 13V3 M13 13V6" />
      {:else if style === "mirror"}<path d="M3 10V6 M8 13V3 M13 11V5" />
      {:else if style === "peaks"}<path d="M3 13V9 M8 13V6 M13 13V10 M2 6h2 M7 3h2 M12 7h2" stroke-width="1.6" />
      {:else if style === "wave"}<path d="M1.5 9c2-5 3.5-5 5.5 0s3.5 5 5.5 0" />
      {:else}<circle cx="8" cy="8" r="2.5" stroke-width="1.8" /><path d="M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M3.4 12.6l1.4-1.4M11.2 4.8l1.4-1.4" stroke-width="1.8" />{/if}
    </svg>
  </button>
</div>

<style>
  /* Under the title and artist, so the title keeps the row's width. */
  .stage-bars { display: flex; align-items: flex-end; gap: 8px; margin-top: 10px; }
  /* Idle: short gray bars. Playing: full-height bars scaled to the stage's levels about 30 times a
     second; the short transition smooths the steps between frames, and reduced motion drops it. In a
     narrow card the bars give up width, down to 64 px, and the style button keeps its own: at the
     narrowest three-column window, 1000 px, the strip has 103 px. */
  .eq { --eq-h: 40px; position: relative; display: flex; align-items: flex-end; gap: 4px; height: var(--eq-h); flex: 0 1 132px; min-width: 64px; }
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
  .style-btn { flex: none; width: 26px; height: 22px; }
  .style-btn:focus-visible { outline-offset: 0; }
</style>
