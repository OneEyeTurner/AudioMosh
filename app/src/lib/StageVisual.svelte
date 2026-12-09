<script lang="ts">
  import { untrack } from "svelte";
  import { store } from "./store.svelte";
  import { stageLevels } from "./levels.svelte";
  import { beatStrength } from "./levels";
  import type { Visual } from "./visuals.ts";
  import { painterFor } from "./visuals/index.ts";
  import { parseColor, restGray } from "./visuals/color.ts";
  import { clamp, copyRgb, geometryOf, makeLive, pushBeat, stepLive, stillLive } from "./visuals/paint.ts";
  import type { Colors, Live, Painter, Rgb, Scene } from "./visuals/paint.ts";

  // The canvases of one stage visual, laid over the stage card: `back` under the card's text and
  // cover, `front` over them. The painters in `visuals/` draw on them; this component measures the
  // card, feeds the painters the music from `stageLevels`, and decides when a frame is worth
  // drawing:
  //   - one animation-frame loop, only while levels flow or a painter is still settling, and not
  //     while the window is hidden, Settings covers the room or motion is reduced;
  //   - under reduced motion, one still frame, drawn again only when the size, the look, the theme,
  //     the cover, the colors or the sounding change;
  //   - a paused stage rests in gray, and a stage with nothing on it draws nothing.
  let {
    visual,
    stage,
    row,
    cover,
    hasCover,
  }: {
    visual: Visual;
    /** What the card shows, as its `data-state` says. */
    stage: "idle" | "playing" | "paused";
    /** The card's row, which the visual lays itself out by. */
    row: HTMLElement | undefined;
    /** The box around the cover, or the placeholder disc. A beat grows it with a transform. */
    cover: HTMLElement | undefined;
    /** The stage shows a real cover, not the placeholder disc. */
    hasCover: boolean;
  } = $props();

  const root = document.documentElement;
  /** The colors are read this often at most, in ms: often enough that the 2 s mood fade shows. */
  const COLORS_EVERY_MS = 250;
  /** A new palette fades in over 2 s, so frames keep coming for a little longer than that. */
  const FADE_MS = 2500;

  let back: HTMLCanvasElement | undefined;
  let front: HTMLCanvasElement | undefined;
  let bctx: CanvasRenderingContext2D | null = null;
  let fctx: CanvasRenderingContext2D | null = null;

  // What the page says, which the loop and the still frame both wait on.
  let reduce = $state(root.dataset.motion === "reduce");
  let dark = $state(root.dataset.theme !== "light");
  let visible = $state(document.visibilityState === "visible");

  // The loop's own state, which nothing renders from.
  let raf = 0;
  let timer = 0;
  let looping = false;
  let lastT = 0;
  let painter: Painter | null = null;
  let painterKey = "";
  let live: Live = makeLive();
  let seenBeat: number | null = null;
  let scene: Scene | null = null;
  let measureStale = true;
  let colorsStale = true;
  let colorsAt = -Infinity;
  let fadeUntil = 0;
  let thump = 1;
  const colors: Colors = { c1: [139, 92, 246], c2: [34, 211, 238], gray: [58, 66, 80], dark: true };
  const style = getComputedStyle(root);

  const canDraw = () => visible && !store.settingsOpen && !!back && !!front;

  function wake() {
    if (!raf && canDraw()) raf = requestAnimationFrame(tick);
  }

  /** A color the root defines, read as the webview computes it. */
  function read(name: string, ctx: CanvasRenderingContext2D, into: Rgb) {
    const text = style.getPropertyValue(name);
    let c = parseColor(text);
    if (!c && text.trim()) {
      // A form `parseColor` does not know: the canvas turns any CSS color into `#rrggbb`.
      ctx.save();
      ctx.fillStyle = "#000";
      ctx.fillStyle = text;
      c = parseColor(String(ctx.fillStyle));
      ctx.restore();
    }
    if (c) copyRgb(into, c);
  }

  /** Reads `--mood-1`, `--mood-2` and `--border`, at most 4 times a second. */
  function readColors(now: number, ctx: CanvasRenderingContext2D) {
    if (now - colorsAt < COLORS_EVERY_MS) {
      // A change that came too soon is read on a frame, or by a timer when none is coming.
      if (colorsStale && !timer && !looping) timer = window.setTimeout(() => ((timer = 0), wake()), COLORS_EVERY_MS - (now - colorsAt));
      return;
    }
    colorsAt = now;
    colorsStale = false;
    colors.dark = dark;
    read("--mood-1", ctx, colors.c1);
    read("--mood-2", ctx, colors.c2);
    const border: Rgb = [0, 0, 0];
    read("--border", ctx, border);
    copyRgb(colors.gray, restGray(border, dark));
  }

  /** Reads the card's box, the row and the cover, and sizes both canvases to them. */
  function measure(card: HTMLElement) {
    const r = card.getBoundingClientRect();
    // The canvases fill the card's padding box, inside its border.
    const ox = r.left + card.clientLeft;
    const oy = r.top + card.clientTop;
    const w = r.width - 2 * card.clientLeft;
    const h = r.height - 2 * card.clientTop;
    const box = (e: HTMLElement) => {
      const q = e.getBoundingClientRect();
      return { x: q.left - ox, y: q.top - oy, w: q.width, h: q.height };
    };
    const dpr = window.devicePixelRatio || 1;
    for (const c of [back!, front!]) {
      const pw = Math.round(w * dpr);
      const ph = Math.round(h * dpr);
      if (c.width !== pw) c.width = pw;
      if (c.height !== ph) c.height = ph;
    }
    const g = geometryOf({ w, h }, box(row!), cover ? box(cover) : null, {
      scale: thump,
      hasCover,
      marginBelow: parseFloat(getComputedStyle(row!).marginBottom) || 0,
      gap: parseFloat(getComputedStyle(card).rowGap) || 0,
    });
    scene = { ...g, colors };
  }

  function setThump(s: number) {
    if (s === thump) return;
    thump = s;
    if (cover) cover.style.transform = s > 1.0005 ? `scale(${s.toFixed(4)})` : "";
  }

  function tick() {
    raf = 0;
    if (!canDraw() || !row) {
      looping = false;
      return;
    }
    bctx ??= back!.getContext("2d")!;
    fctx ??= front!.getContext("2d")!;
    const now = performance.now();
    const dpr = window.devicePixelRatio || 1;
    if (measureStale || !scene) {
      measure(back!.parentElement!);
      measureStale = false;
    }
    bctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    fctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    const g = scene!;
    bctx.clearRect(0, 0, g.w, g.h);
    fctx.clearRect(0, 0, g.w, g.h);
    if (stage === "idle") {
      // Nothing on stage: nothing drawn, and the next song starts a picture of its own.
      painter = null;
      live = makeLive();
      looping = false;
      setThump(1);
      return;
    }
    readColors(now, bctx);
    const key = `${visual}:${reduce}`;
    if (!painter || key !== painterKey) {
      painter = painterFor(visual);
      painterKey = key;
      live = makeLive();
      seenBeat = stageLevels.beatAt;
    }
    let settling = false;
    if (reduce) {
      stillLive(live);
    } else {
      // The first frame of a loop, or a redraw, lets no time pass; the next ones follow the clock.
      const dt = looping ? clamp((now - lastT) / 1000, 0, 0.05) : 0;
      const frame = stageLevels.frame;
      settling = stepLive(live, frame ? frame.bands : null, dt, now / 1000);
      const beat = stageLevels.beatAt;
      if (beat !== null && beat !== seenBeat && frame) pushBeat(live, beat / 1000, beatStrength(frame));
      seenBeat = beat;
    }
    live.sounding = stage === "playing";
    const moving = painter.draw(bctx, fctx, g, live);
    setThump(painter.thump ?? 1);
    lastT = now;
    looping = !reduce && (stageLevels.flowing || moving || settling || now < fadeUntil);
    if (looping) raf = requestAnimationFrame(tick);
  }

  // The page's facts, and the card's size.
  $effect(() => {
    const onVisible = () => (visible = document.visibilityState === "visible");
    document.addEventListener("visibilitychange", onVisible);
    // `App` sets the motion and the theme on the root, and the cover's colors in its style.
    const changed = new MutationObserver(() => {
      reduce = root.dataset.motion === "reduce";
      dark = root.dataset.theme !== "light";
      colorsStale = true;
      if (!reduce) fadeUntil = performance.now() + FADE_MS;
      wake();
    });
    changed.observe(root, { attributes: true, attributeFilter: ["data-motion", "data-theme", "data-accent", "data-mood", "style"] });
    const resized = new ResizeObserver(() => {
      measureStale = true;
      wake();
    });
    resized.observe(back!.parentElement!);
    const release = stageLevels.read();
    return () => {
      release();
      resized.disconnect();
      changed.disconnect();
      document.removeEventListener("visibilitychange", onVisible);
      cancelAnimationFrame(raf);
      clearTimeout(timer);
      raf = timer = 0;
      setThump(1);
    };
  });

  // Anything that changes the picture wakes the loop, or draws the still frame once.
  $effect(() => {
    void [visual, stage, hasCover, row, cover, reduce, dark, visible, store.settingsOpen, stageLevels.flowing];
    untrack(() => {
      measureStale = true;
      colorsStale = true;
      // A cover that came or went has no thump on it yet.
      if (cover) cover.style.transform = "";
      thump = 1;
      wake();
    });
  });
</script>

<canvas class="fx back" bind:this={back} aria-hidden="true" data-testid="stage-visual-back"></canvas>
<canvas class="fx front" bind:this={front} aria-hidden="true" data-testid="stage-visual-front"></canvas>

<style>
  /* Over the whole card, which `StageCard` makes a stacking context of its own: `back` sits under
     the card's text and cover, `front` over them. Neither takes a click. */
  .fx { position: absolute; inset: 0; width: 100%; height: 100%; pointer-events: none; }
  .back { z-index: -1; }
  .front { z-index: 2; }
</style>
