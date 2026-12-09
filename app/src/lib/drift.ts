import type { RGB } from "./appearance";
import type { Ground } from "./theme";

// How the backdrop's four fields move, as pure functions of time. Each field follows a slow
// Lissajous path: its x and y swing with different periods, and its size breathes with a third, all
// primes between 47 and 101 seconds, so the four never line up and the window never repeats
// itself in a way the eye catches. `Backdrop.svelte` paints the result.

/** How often the backdrop repaints while it drifts. Each update repaints the whole window, and a
 * field moves at most about 2.3 px per update on a 1280 × 800 window, too little to see as a step. */
export const UPDATES_PER_SECOND = 6;

/** Per field: x and y swing as a fraction of the window, the periods of x, y and size in seconds,
 * the size swing as a fraction, and the phase. */
const PATHS = [
  { ax: 0.09, ay: 0.07, px: 61, py: 47, sc: 0.1, ps: 83, phase: 0 },
  { ax: 0.1, ay: 0.08, px: 73, py: 53, sc: 0.12, ps: 97, phase: 1.7 },
  { ax: 0.08, ay: 0.09, px: 89, py: 59, sc: 0.1, ps: 71, phase: 3.1 },
  { ax: 0.11, ay: 0.06, px: 67, py: 79, sc: 0.14, ps: 101, phase: 4.4 },
] as const;

const TAU = 2 * Math.PI;

/** Where each field sits at `t` seconds, as the offset from its anchor in fractions of the window's
 * width and height, and the factor on its size. Time 0 is the still frame reduced motion shows. */
export function drift(t: number): { dx: number; dy: number; scale: number }[] {
  return PATHS.map((p) => ({
    dx: p.ax * Math.sin((TAU * t) / p.px + p.phase),
    dy: p.ay * Math.sin((TAU * t) / p.py + p.phase * 1.3),
    scale: 1 + p.sc * Math.sin((TAU * t) / p.ps + p.phase),
  }));
}

/** The bass glow: its center as fractions of the window's width and height, its radius in vmax,
 * and its opacity at full bass. */
export const GLOW = { alpha: 0.85, x: 0.5, y: 0.34, radius: 55 };
const RISE_S = 0.25;
const FALL_S = 0.6;
const BASS_FLOOR = 0.25;
const BASS_SPAN = 0.6;

/** The glow's target brightness, 0 to 1, for a frame's `bands` (each 0 to 1, bass first). */
export function bassOf(bands: readonly number[]): number {
  const bass = ((bands[0] ?? 0) + (bands[1] ?? 0)) / 2;
  return Math.min(1, Math.max(0, (bass - BASS_FLOOR) / BASS_SPAN));
}

/** The glow `dt` seconds on as it follows `target`, both from 0 to 1. */
export function breathe(glow: number, target: number, dt: number): number {
  const tau = target > glow ? RISE_S : FALL_S;
  return glow + (target - glow) * (1 - Math.exp(-Math.max(0, dt) / tau));
}

/** The lightest of the ground's field colors in the dark theme, the darkest in the light one. */
export function glowColor(g: Ground): RGB {
  const lum = ([r, gr, b]: RGB) => 0.2126 * r + 0.7152 * gr + 0.0722 * b;
  const sign = g.theme === "dark" ? 1 : -1;
  return g.fields.reduce((best, f) => (sign * (lum(f.color) - lum(best)) > 0 ? f.color : best), g.fields[0]?.color ?? g.base);
}
