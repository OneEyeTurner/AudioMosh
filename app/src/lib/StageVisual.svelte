<script lang="ts">
  import { untrack } from "svelte";
  import { store } from "./store.svelte";
  import { stageLevels } from "./levels.svelte";
  import { beatStrength } from "./levels";
  import type { Visual } from "./visuals.ts";
  import { painterFor } from "./visuals/index.ts";
  import { parseColor, restGray } from "./visuals/color.ts";
  import { clamp, copyRgb, geometryOf, makeLive, paintMask, pushBeat, stepLive, stillLive } from "./visuals/paint.ts";
  import type { Box, Colors, Live, Open, Painter, Rgb, Scene } from "./visuals/paint.ts";

  /** Left, top, right, bottom, in the window's coordinates. */
  type Clip = [number, number, number, number];

  // `back` lies under the card's text and cover, `front` over them. `back` reaches past the card
  // into the page's gutter, so a picture ends in its own shape and not at the card's box, and the
  // painters still draw in the card's coordinates. The frame loop runs only while
  // levels flow or a painter is still settling, and not while the window is hidden, Settings covers
  // the room or motion is reduced; reduced motion draws one still frame per change instead.
  let {
    visual,
    stage,
    row,
    cover,
    hasCover,
  }: {
    visual: Visual;
    stage: "idle" | "playing" | "paused";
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
  /** What each frame erases from `back`: its edges and around the card's text (`paintMask`). */
  const mask = document.createElement("canvas");

  let reduce = $state(root.dataset.motion === "reduce");
  let dark = $state(root.dataset.theme !== "light");
  let visible = $state(document.visibilityState === "visible");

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

  function measure(card: HTMLElement) {
    const r = card.getBoundingClientRect();
    const ox = r.left + card.clientLeft;
    const oy = r.top + card.clientTop;
    const w = r.width - 2 * card.clientLeft;
    const h = r.height - 2 * card.clientTop;
    const box = (e: HTMLElement) => {
      const q = e.getBoundingClientRect();
      return { x: q.left - ox, y: q.top - oy, w: q.width, h: q.height };
    };
    const view = box(back!);
    const dpr = window.devicePixelRatio || 1;
    const size = (c: HTMLCanvasElement, cw: number, ch: number) => {
      const pw = Math.round(cw * dpr);
      const ph = Math.round(ch * dpr);
      if (c.width !== pw) c.width = pw;
      if (c.height !== ph) c.height = ph;
    };
    size(back!, view.w, view.h);
    size(mask, view.w, view.h);
    size(front!, w, h);
    const m = mask.getContext("2d")!;
    m.setTransform(dpr, 0, 0, dpr, -view.x * dpr, -view.y * dpr);
    m.clearRect(view.x, view.y, view.w, view.h);
    paintMask(m, view, openSides(card, back!), textBoxes(card, ox, oy));
    const g = geometryOf({ w, h }, box(row!), cover ? box(cover) : null, {
      scale: thump,
      hasCover,
      marginBelow: parseFloat(getComputedStyle(row!).marginBottom) || 0,
      gap: parseFloat(getComputedStyle(card).rowGap) || 0,
      view,
    });
    scene = { ...g, colors };
  }

  /** The sides of `canvas` that reach the edge of what scrolls the card, which in the room is the
   * window's own edge: the nearest element above the card that clips its overflow. */
  function openSides(card: HTMLElement, canvas: HTMLElement): Open {
    let e = card.parentElement;
    while (e && getComputedStyle(e).overflowX === "visible") e = e.parentElement;
    if (!e) return { left: false, right: false };
    const left = e.getBoundingClientRect().left + e.clientLeft;
    const c = canvas.getBoundingClientRect();
    return { left: c.left <= left + 0.5, right: c.right >= left + e.clientWidth - 0.5 };
  }

  /** Each line of text the card shows, from its text nodes, in the card's coordinates: none under
   * an element at opacity 0 or not visible (a tip, the scrub bubble), and each cut by every
   * element up to the card that clips its overflow, so a screen reader's 1 px line (`.sr-only`) or
   * text cut off with an ellipsis clears no more than shows, a `<bdi>` inside them included. */
  function textBoxes(card: HTMLElement, ox: number, oy: number): Box[] {
    const boxes: Box[] = [];
    const all: Clip = [-Infinity, -Infinity, Infinity, Infinity];
    const clips = new Map<Element, Clip | null>();
    const clipOf = (e: Element | null): Clip | null => {
      if (!e || e === card) return all;
      let c = clips.get(e);
      if (c === undefined) {
        const style = getComputedStyle(e);
        const up = clipOf(e.parentElement);
        if (!up || style.opacity === "0" || style.visibility !== "visible") c = null;
        else {
          const r = e.getBoundingClientRect();
          const x = style.overflowX !== "visible";
          const y = style.overflowY !== "visible";
          c = [x ? Math.max(up[0], r.left) : up[0], y ? Math.max(up[1], r.top) : up[1], x ? Math.min(up[2], r.right) : up[2], y ? Math.min(up[3], r.bottom) : up[3]];
        }
        clips.set(e, c);
      }
      return c;
    };
    const walk = document.createTreeWalker(card, NodeFilter.SHOW_TEXT);
    const range = document.createRange();
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      const cut = n.nodeValue?.trim() ? clipOf(n.parentElement) : null;
      if (!cut) continue;
      range.selectNodeContents(n);
      for (const q of range.getClientRects()) {
        const x = Math.max(q.left, cut[0]);
        const y = Math.max(q.top, cut[1]);
        const w = Math.min(q.right, cut[2]) - x;
        const h = Math.min(q.bottom, cut[3]) - y;
        if (w >= 2 && h >= 2) boxes.push({ x: x - ox, y: y - oy, w, h });
      }
    }
    return boxes;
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
    const g = scene!;
    bctx.setTransform(dpr, 0, 0, dpr, -g.view.x * dpr, -g.view.y * dpr);
    fctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    bctx.clearRect(g.view.x, g.view.y, g.view.w, g.view.h);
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
      const dt = looping ? clamp((now - lastT) / 1000, 0, 0.05) : 0;
      const frame = stageLevels.frame;
      settling = stepLive(live, frame ? frame.bands : null, dt, now / 1000);
      const beat = stageLevels.beatAt;
      if (beat !== null && beat !== seenBeat && frame) pushBeat(live, beat / 1000, beatStrength(frame));
      seenBeat = beat;
    }
    live.sounding = stage === "playing";
    const moving = painter.draw(bctx, fctx, g, live);
    bctx.save();
    bctx.setTransform(1, 0, 0, 1, 0, 0);
    bctx.globalCompositeOperation = "destination-out";
    bctx.drawImage(mask, 0, 0);
    bctx.restore();
    setThump(painter.thump ?? 1);
    lastT = now;
    looping = !reduce && (stageLevels.flowing || moving || settling || now < fadeUntil);
    if (looping) raf = requestAnimationFrame(tick);
  }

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
    // The card's text moves the mask: a new title, the time left, a status, a tip that opens.
    const retexted = new MutationObserver(() => {
      measureStale = true;
      wake();
    });
    retexted.observe(back!.parentElement!, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ["class", "hidden"] });
    const release = stageLevels.read();
    return () => {
      release();
      retexted.disconnect();
      resized.disconnect();
      changed.disconnect();
      document.removeEventListener("visibilitychange", onVisible);
      cancelAnimationFrame(raf);
      clearTimeout(timer);
      raf = timer = 0;
      setThump(1);
    };
  });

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
     the card's text and cover, `front` over them. Neither takes a click. `back` reaches into the
     gutter around the card (`--gutter`, the room page's own padding), where there is no control
     and no text. */
  .fx { position: absolute; inset: 0; width: 100%; height: 100%; pointer-events: none; }
  .back { z-index: -1; inset: calc(-1 * var(--gutter, 0px)); width: calc(100% + 2 * var(--gutter, 0px)); height: calc(100% + 2 * var(--gutter, 0px)); }
  .front { z-index: 2; }
</style>
