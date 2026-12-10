// What every stage visual shares. No DOM and no clock, so `node --test` runs `paint.test.ts`.
// `docs/design/stage-visuals.md` says what each visual shows; #150's history keeps the prototype the
// owner signed off on.

import { loudness } from "../levels.ts";

export const TAU = Math.PI * 2;
export const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v));
export const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
/** 0 to 1 as `x` goes from `e0` to `e1`, eased. `e0` may be above `e1`. */
export const smoothstep = (e0: number, e1: number, x: number) => {
  const t = clamp((x - e0) / (e1 - e0), 0, 1);
  return t * t * (3 - 2 * t);
};

export type Rgb = [number, number, number];
export const WHITE: Rgb = [255, 255, 255];

export const rgba = (c: ArrayLike<number>, a: number) => `rgba(${c[0] | 0},${c[1] | 0},${c[2] | 0},${clamp(a, 0, 1).toFixed(3)})`;
/** `out` set to `t` of the way from `a` to `b`. Returns `out`, so a hot loop keeps one. */
export function mixInto(out: Rgb, a: ArrayLike<number>, b: ArrayLike<number>, t: number): Rgb {
  out[0] = lerp(a[0], b[0], t);
  out[1] = lerp(a[1], b[1], t);
  out[2] = lerp(a[2], b[2], t);
  return out;
}
export function copyRgb(out: Rgb, c: ArrayLike<number>): Rgb {
  out[0] = c[0];
  out[1] = c[1];
  out[2] = c[2];
  return out;
}
export const mixc = (a: ArrayLike<number>, b: ArrayLike<number>, t: number): Rgb => mixInto([0, 0, 0], a, b, t);

/** A small seeded generator, from 0 up to 1, so a still frame is the same every time. */
export function rng(seed: number): () => number {
  let s = seed >>> 0 || 1;
  return () => (s = (s * 1664525 + 1013904223) >>> 0) / 4294967296;
}

export const BANDS = 7;

/** The level at `u` from 0 to 1 along the seven bands, eased between neighbors. */
export function bandAt(lv: ArrayLike<number>, u: number): number {
  const x = clamp(u, 0, 1) * (BANDS - 1);
  const i = Math.floor(x);
  const f = x - i;
  const a = lv[i];
  const b = lv[Math.min(BANDS - 1, i + 1)];
  return a + ((b - a) * (1 - Math.cos(f * Math.PI))) / 2;
}

/** The radius at angle `th` of a rounded square of half-width `R`: `p` of 2 is a circle, and
 * higher is squarer. The cover's own corners sit near 5. */
export function squircleR(th: number, R: number, p: number): number {
  const c = Math.abs(Math.cos(th));
  const s = Math.abs(Math.sin(th));
  return R / Math.pow(Math.pow(c, p) + Math.pow(s, p), 1 / p);
}

export interface PathContext {
  beginPath(): void;
  moveTo(x: number, y: number): void;
  bezierCurveTo(c1x: number, c1y: number, c2x: number, c2y: number, x: number, y: number): void;
  closePath(): void;
}

/** A smooth closed curve through the first `n` points of `xy`, a flat list of x and y: a
 * Catmull-Rom spline as cubic Béziers, so it passes through every point. */
export function closedPath(ctx: PathContext, xy: ArrayLike<number>, n: number): void {
  ctx.beginPath();
  ctx.moveTo(xy[0], xy[1]);
  for (let i = 0; i < n; i++) {
    const a = ((i + n - 1) % n) * 2;
    const b = i * 2;
    const c = ((i + 1) % n) * 2;
    const d = ((i + 2) % n) * 2;
    ctx.bezierCurveTo(
      xy[b] + (xy[c] - xy[a]) / 6,
      xy[b + 1] + (xy[c + 1] - xy[a + 1]) / 6,
      xy[c] - (xy[d] - xy[b]) / 6,
      xy[c + 1] - (xy[d + 1] - xy[b + 1]) / 6,
      xy[c],
      xy[c + 1],
    );
  }
  ctx.closePath();
}

/** The colors a card draws in. The dark theme adds light to light (`lighter`), the light theme
 * lays color over color. `StageVisual` keeps one and changes it in place. */
export interface Colors {
  /** `--mood-1` and `--mood-2`, the cover's two hues. */
  c1: Rgb;
  c2: Rgb;
  /** What a stage at rest is drawn in: the card's border, a little toward the text. */
  gray: Rgb;
  dark: boolean;
}

export const lighter = (ctx: CanvasRenderingContext2D, c: Colors) => {
  ctx.globalCompositeOperation = c.dark ? "lighter" : "source-over";
};

const halfway: Rgb = [0, 0, 0];

export function glowAt(ctx: CanvasRenderingContext2D, c1: Rgb, c2: Rgb, x: number, y: number, r0: number, r1: number, a: number) {
  const gr = ctx.createRadialGradient(x, y, r0, x, y, r1);
  gr.addColorStop(0, rgba(c1, a));
  gr.addColorStop(0.5, rgba(mixInto(halfway, c1, c2, 0.5), a * 0.55));
  gr.addColorStop(1, rgba(c2, 0));
  ctx.fillStyle = gr;
  ctx.fillRect(x - r1, y - r1, r1 * 2, r1 * 2);
}

/** The card's own padding on the left, in px (`.stage` in `StageCard.svelte`). */
export const PAD = 18;

/** The card's geometry in CSS px, from the top left of its padding box. */
export interface Geometry {
  w: number;
  h: number;
  /** What the back canvas covers: the card and the gutter around it, so `x` and `y` are 0 or
   * less. Nothing shows outside it, and `clipAbove` keeps every painter but the aurora above `limit`. */
  view: Box;
  pad: number;
  /** A real cover, not the placeholder disc or nothing: its corners are squarer than a circle. */
  hasCover: boolean;
  coverX: number;
  coverY: number;
  /** The cover's side, 0 when the card shows none. */
  coverS: number;
  /** The cover's center, or where it would be: the row's left padding, halfway down the row. */
  cx: number;
  cy: number;
  rowY: number;
  rowH: number;
  /** Nothing but the aurora draws below this: the row's margin and the card's gap, down to the
   * top of the stage bar. */
  limit: number;
}

export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** The geometry from what the DOM measured. `cover` is the cover's box as the screen shows it,
 * which includes a thump of `scale`, or null with no cover element: the card then reads as the
 * stage does with nothing to ring. `view` is the back canvas's box, the card's own when left out. */
export function geometryOf(card: { w: number; h: number }, row: Box, cover: Box | null, o: { scale: number; hasCover: boolean; marginBelow: number; gap: number; view?: Box }): Geometry {
  const s = o.scale > 0 ? o.scale : 1;
  const side = cover ? cover.w / s : 0;
  const cx = cover ? cover.x + cover.w / 2 : PAD;
  const cy = cover ? cover.y + cover.h / 2 : row.y + row.h / 2;
  return {
    w: card.w,
    h: card.h,
    view: o.view ?? { x: 0, y: 0, w: card.w, h: card.h },
    pad: PAD,
    hasCover: !!cover && o.hasCover,
    coverX: cx - side / 2,
    coverY: cy - side / 2,
    coverS: side,
    cx,
    cy,
    rowY: row.y,
    rowH: row.h,
    limit: row.y + row.h + o.marginBelow + o.gap,
  };
}

export interface Scene extends Geometry {
  colors: Colors;
}

/** `at` is seconds on the page's clock, `s` the strength from 0.35 to 1. */
export interface Beat {
  at: number;
  s: number;
}

/** What a painter reads of the music, one set for the whole card. */
export interface Live {
  /** The seven bands, bass first, each from 0 to 1, followed over about 45 ms. */
  lv: Float32Array;
  bass: number;
  mid: number;
  high: number;
  loud: number;
  /** The newest beat last. */
  beats: Beat[];
  /** Seconds on the page's clock, and since the last frame (at most 50 ms). */
  t: number;
  dt: number;
  /** The stage plays: color and motion. Otherwise the picture rests in gray. */
  sounding: boolean;
  /** Reduced motion: one still frame, from the calm levels, with no beats. */
  still: boolean;
}

export function makeLive(): Live {
  return { lv: new Float32Array(BANDS), bass: 0, mid: 0, high: 0, loud: 0, beats: [], t: 0, dt: 0.016, sounding: false, still: false };
}

/** How fast the bands follow the frames, in seconds: a frame every 33 ms then reads as motion. */
export const FOLLOW_S = 0.045;
/** Below this a band counts as silent: under half a step of the engine's bytes. */
const SILENT = 0.002;

function summarize(L: Live) {
  const l = L.lv;
  L.bass = Math.max(l[0], l[1] * 0.9);
  L.mid = (l[2] + l[3] + l[4]) / 3;
  L.high = (l[5] + l[6]) / 2;
  L.loud = loudness(l);
}

/** Moves the bands `dt` seconds toward `bands` (0 to 1 each), or toward silence with none, and
 * sets the clock. Returns whether a band still sounds. */
export function stepLive(L: Live, bands: ArrayLike<number> | null, dt: number, t: number): boolean {
  L.t = t;
  L.dt = dt;
  L.still = false;
  const k = 1 - Math.exp(-dt / FOLLOW_S);
  let sounds = false;
  for (let b = 0; b < BANDS; b++) {
    const target = bands ? bands[b] : 0;
    L.lv[b] += (target - L.lv[b]) * k;
    if (L.lv[b] < SILENT && target === 0) L.lv[b] = 0;
    if (L.lv[b] > 0) sounds = true;
  }
  summarize(L);
  return sounds;
}

/** The levels a still frame holds under reduced motion: a hill that falls from bass to treble. */
export const STILL_BANDS: readonly number[] = [0.62, 0.56, 0.5, 0.44, 0.38, 0.32, 0.26];

/** Sets `L` to the still frame: the calm levels, no beats, no time. */
export function stillLive(L: Live) {
  L.lv.set(STILL_BANDS);
  summarize(L);
  L.beats.length = 0;
  L.t = 0;
  L.dt = 0;
  L.still = true;
}

/** Beats older than this no painter can still show. */
const BEAT_KEPT_S = 8;
const BEATS_KEPT = 40;

/** Notes a beat at `at` seconds, hit at strength `s`, and drops the ones nothing shows any more. */
export function pushBeat(L: Live, at: number, s: number) {
  L.beats.push({ at, s });
  while (L.beats.length > BEATS_KEPT || (L.beats.length > 1 && L.t - L.beats[0].at > BEAT_KEPT_S)) L.beats.shift();
}

/** An envelope this small shows nothing: under a fifth of a px on a glow 100 px wide. */
const FAINT = 0.002;

/** The newest beat as an envelope that starts at its strength and decays over `tau` seconds, down
 * to exactly 0 once it is too faint to show, so a picture that waits on it can come to rest. */
export function beatEnv(L: Live, tau: number): number {
  const b = L.beats[L.beats.length - 1];
  if (!b) return 0;
  const age = L.t - b.at;
  const e = age < 0 ? 0 : b.s * Math.exp(-age / tau);
  return e < FAINT ? 0 : e;
}

/** How far in from its own edges the back canvas fades out, in CSS px. */
export const EDGE_FADE = 32;
/** How far around each line of text the back canvas is clear, and how far past that it fades back
 * in, in CSS px. */
export const TEXT_CLEAR = 3;
export const TEXT_FADE = 16;

/** The sides of the back canvas that lie on the window's own edge. A picture runs off the window
 * there as it would off a page, so that side has no fade. */
export interface Open {
  left: boolean;
  right: boolean;
}
export const CLOSED: Open = { left: false, right: false };

/** Paints, on a clear canvas the size of the back canvas, what to erase from it after each frame
 * (`destination-out`): an alpha of 1 erases all. `view` is the canvas's box in the card's
 * coordinates, which `ctx` draws in. The card is open on the room's ground, with no border for a
 * glow to end at, so the outer `EDGE_FADE` of the canvas fades out, except on a side that is
 * `open`. Each box of `texts`, and
 * `TEXT_CLEAR` around it, is erased whole, fading over `TEXT_FADE` more: `theme.ts` gives the
 * text its contrast against the ground itself, with too little to spare for a visual under it
 * (muted text keeps 4.5:1 under no more than about a sixth of a mood color). Fades that overlap
 * add up, as two masks laid over each other would. */
export function paintMask(ctx: CanvasRenderingContext2D, view: Box, open: Open, texts: readonly Box[]) {
  const { x: x0, y: y0, w, h } = view;
  const x1 = x0 + w;
  const y1 = y0 + h;
  const f = Math.min(EDGE_FADE, w / 2, h / 2);
  if (!open.left) ramp(ctx, x0, 0, x0 + f, 0, x0, y0, f, h);
  if (!open.right) ramp(ctx, x1, 0, x1 - f, 0, x1 - f, y0, f, h);
  ramp(ctx, 0, y0, 0, y0 + f, x0, y0, w, f);
  ramp(ctx, 0, y1, 0, y1 - f, x0, y1 - f, w, f);
  for (const t of texts) {
    const x = t.x - TEXT_CLEAR;
    const y = t.y - TEXT_CLEAR;
    const bw = t.w + 2 * TEXT_CLEAR;
    const bh = t.h + 2 * TEXT_CLEAR;
    const r = TEXT_FADE;
    ctx.fillStyle = "#000";
    ctx.fillRect(x, y, bw, bh);
    ramp(ctx, x, 0, x - r, 0, x - r, y, r, bh);
    ramp(ctx, x + bw, 0, x + bw + r, 0, x + bw, y, r, bh);
    ramp(ctx, 0, y, 0, y - r, x, y - r, bw, r);
    ramp(ctx, 0, y + bh, 0, y + bh + r, x, y + bh, bw, r);
    corner(ctx, x, y, -r, -r);
    corner(ctx, x + bw, y, r, -r);
    corner(ctx, x, y + bh, -r, r);
    corner(ctx, x + bw, y + bh, r, r);
  }
}

/** A fade from opaque to clear that eases at both ends (a smoothstep), so it shows no line where it
 * starts or ends. */
const EASED = [0, 0.25, 0.5, 0.75, 1].map((t) => [t, `rgba(0, 0, 0, ${(1 - smoothstep(0, 1, t)).toFixed(3)})`] as const);

function fade(g: CanvasGradient) {
  for (const [t, c] of EASED) g.addColorStop(t, c);
  return g;
}

/** A rectangle that goes from opaque at (x0, y0) to clear at (x1, y1). */
function ramp(ctx: CanvasRenderingContext2D, x0: number, y0: number, x1: number, y1: number, x: number, y: number, rw: number, rh: number) {
  ctx.fillStyle = fade(ctx.createLinearGradient(x0, y0, x1, y1));
  ctx.fillRect(x, y, rw, rh);
}

/** The quarter circle off a box's corner at (x, y), toward (x + dx, y + dy), fading as the edges do. */
function corner(ctx: CanvasRenderingContext2D, x: number, y: number, dx: number, dy: number) {
  const r = Math.abs(dx);
  ctx.fillStyle = fade(ctx.createRadialGradient(x, y, 0, x, y, r));
  ctx.fillRect(Math.min(x, x + dx), Math.min(y, y + dy), r, Math.abs(dy));
}

/** Keeps what a painter draws from crossing `scene.limit`, where the stage bar begins. Every
 * painter calls it first, except the aurora, which lights the whole card. */
export function clipAbove(ctx: CanvasRenderingContext2D, scene: Scene) {
  const v = scene.view;
  ctx.beginPath();
  ctx.rect(v.x, v.y, v.w, scene.limit - v.y);
  ctx.clip();
}

/** A painter keeps its own state in a closure and draws one frame at a time. */
export interface Painter {
  /** Draws a frame on `back`, which lies under the card's text and cover, and `front`, over them.
   * Returns whether the next frame would differ though no new levels came: a picture still
   * moving. The loop stops when this is false and no levels flow, so the last frame drawn is the
   * resting one. */
  draw(back: CanvasRenderingContext2D, front: CanvasRenderingContext2D, scene: Scene, live: Live): boolean;
  /** How much the cover grows on this frame, 1 for none. Read after `draw`. */
  readonly thump?: number;
}

export function compose(parts: readonly Painter[]): Painter {
  let thump = 1;
  return {
    draw(b, f, scene, live) {
      let moving = false;
      thump = 1;
      for (const p of parts) {
        b.save();
        f.save();
        if (p.draw(b, f, scene, live)) moving = true;
        b.restore();
        f.restore();
        thump = Math.max(thump, p.thump ?? 1);
      }
      return moving;
    },
    get thump() {
      return thump;
    },
  };
}
