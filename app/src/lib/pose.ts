// The pose a saucer is drawn in, and the easing the poses share. Everything that moves a saucer
// (a dance, a move, a reaction, a crash) writes into one `Pose` for the frame, and the draw step
// reads it: this is `review.html`'s `P`. This module has no Svelte or Tauri imports, so
// `node --test` runs the tests of the modules that use it.

export const clamp01 = (x: number): number => Math.max(0, Math.min(1, x));
/** In and out: slow at both ends, 0 to 1 over x from 0 to 1. */
export const ease = (x: number): number => {
  x = clamp01(x);
  return x < 0.5 ? 2 * x * x : 1 - (-2 * x + 2) ** 2 / 2;
};
/** A hump: 0 at x = 0 and 1, 1 in the middle, 0 outside. */
export const bump = (x: number): number => Math.sin(Math.PI * clamp01(x));
export const frac = (x: number): number => x - Math.floor(x);

/** Arm angles in degrees, left then right: 0 hangs, 180 points up. */
export type Arms = [number, number];

/** What the draw step reads. Every field starts at rest (`freshPose`). `dx`, `dy`, `rot`, `sx`, `sy`
 * and `alpha` move, turn, stretch and fade the saucer as a whole; `rx`, `ry`, `rr` and `rs` do the
 * same to the rider (the alien and its arms) inside the dome; `bx`, `by`, `br`, `bs`, `bsx` and
 * `ba` to the body (rider, dome and hull) apart from the beam and the props. */
export interface Pose {
  dx: number; dy: number; rot: number; sx: number; sy: number; alpha: number;
  rx: number; ry: number; rr: number; rs: number;
  domeY: number; domeR: number;
  /** The tractor beam's strength, 0 to 1. */
  beam: number;
  cow: number; cowY: number; cowR: number;
  /** A glowing ring on the ground (`ring` is its size, `ringA` its opacity). */
  ring: number; ringA: number;
  nova: number; novaA: number;
  spark: number;
  /** The confetti's progress from 0, or -1 for none. */
  confetti: number;
  trail: number;
  /** The glow under the saucer, or null for the dance's own. */
  glow: number | null;
  /** The arms, or null to rest. */
  arms: Arms | null;
  bx: number; by: number; br: number; bs: number; bsx: number; ba: number;
  /** The rider ducks down behind the rim. */
  duck: boolean;
  hole: number; holeR: number;
  orbit: number; orbitT: number;
  disco: number; spots: number; discoR: number;
  /** The meteor's progress from 0 to 1 across the saucer, or -1 for none. */
  meteor: number; mx: number; my: number; mSide: number;
  clone: number;
  streak: number; streakUp: boolean;
}

export const freshPose = (): Pose => ({
  dx: 0, dy: 0, rot: 0, sx: 1, sy: 1, alpha: 1, rx: 0, ry: 0, rr: 0, rs: 1, domeY: 0, domeR: 0,
  beam: 0, cow: 0, cowY: 0, cowR: 0, ring: 0, ringA: 0, nova: 0, novaA: 0, spark: 0, confetti: -1, trail: 0, glow: null, arms: null,
  bx: 0, by: 0, br: 0, bs: 1, bsx: 1, ba: 1, duck: false, hole: 0, holeR: 0, orbit: 0, orbitT: 0, disco: 0, spots: 0, discoR: 0,
  meteor: -1, mx: 0, my: 0, mSide: 1, clone: 0, streak: 0, streakUp: false,
});
