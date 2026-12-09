// What each reaction does to the sender's saucer. Eleven reactions are motions: the alien and its
// saucer act the reaction out for `REACTION_MS`, its emoji a small badge by the dome. `act` poses
// the saucer `q` of the way through (0 to 1), `bt` being the song's beat position; `still` is its
// pose under reduced motion. The tractor beam and the flyby are scenes the saucer plays with its
// own beam and trail instead (`sceneOf`). A new reaction is one more entry. This module has no
// Svelte or Tauri imports, so `node --test` runs `reactions.test.ts`.
import type { ReactionName } from "./bubbles.ts";
import { bump, clamp01, ease, frac, type Pose } from "./pose.ts";

/** How long a reaction plays. `bubbles.ts`'s `REACTION_MS` is the same number. */
export const REACT_MS = 2600;

export interface Motion {
  act(P: Pose, q: number, bt: number): void;
  still(P: Pose): void;
}

/** Rises to 1 over the first 12% of the reaction and falls back over the last 15%. */
const env = (q: number): number => ease(q / 0.12) * (1 - ease((q - 0.85) / 0.15));

type MotionName = Exclude<ReactionName, "tractorBeam" | "flyby">;

/** The reactions that move the alien and its saucer, by name. */
export const MOTIONS: Readonly<Record<MotionName, Motion>> = {
  alien: {
    act(P, q) { const e = env(q); P.ry = -10 * e; P.domeY = -12 * e; P.arms = [20, 150 + 25 * Math.sin(q * Math.PI * 8) * e]; },
    still(P) { P.ry = -10; P.domeY = -12; P.arms = [20, 160]; },
  },
  ufo: {
    act(P, q) { const e = env(q); P.rot += Math.sin(q * Math.PI * 6) * 14 * e; P.dy -= 6 * e; P.glow = 0.4 + 0.6 * e * (0.5 + 0.5 * Math.sin(q * 40)); },
    still(P) { P.rot += 10; P.glow = 1; },
  },
  planet: {
    act(P, q) { const e = env(q); P.orbit = 0.8 * e; P.orbitT = -q * 260; P.dy -= 4 * bump(q); },
    still(P) { P.orbit = 0.8; },
  },
  comet: {
    act(P, q) { const e = env(q); P.dx = 26 * Math.sin(Math.PI * q) * e; P.dy -= 36 * bump(q / 0.55); P.trail = e; P.rot += 14 * Math.sin(q * Math.PI * 2) * e; },
    still(P) { P.dy -= 12; P.trail = 0.9; P.rot += 10; },
  },
  galaxy: {
    act(P, q) { const e = env(q), a = q * Math.PI * 4; P.dx = 10 * (Math.cos(a) - 1) * e; P.dy += 7 * Math.sin(a) * e; P.spark = e * (0.6 + 0.4 * Math.sin(q * 30)); P.rr = 10 * Math.sin(a) * e; },
    still(P) { P.spark = 0.9; },
  },
  invader: {
    act(P, q) {
      const e = env(q), n = Math.min(9, Math.floor(q * 10));
      P.dx = [0, 6, 12, 6, 0, -6, -12, -6, 0, 0][n] * e; P.dy -= (n % 2) * 2 * e; P.arms = n % 2 ? [120, 160] : [160, 120];
    },
    still(P) { P.dx = 6; P.arms = [140, 140]; },
  },
  telescope: {
    act(P, q) { const e = env(q); P.rx = 8 * e; P.ry = -4 * e; P.rr = 14 * Math.sin(q * Math.PI * 3) * e; P.arms = [20, 20 + 145 * e]; },
    still(P) { P.rx = 8; P.ry = -4; P.rr = 12; P.arms = [20, 165]; },
  },
  potion: {
    act(P, q) {
      const e = env(q), j = Math.sin(q * Math.PI * 10) * e;
      P.sx *= 1 + 0.12 * j; P.sy *= 1 - 0.12 * j; P.glow = 0.4 + 0.5 * e; P.dy -= bump((q - 0.62) / 0.12) * 10;
      P.ring = ease((q - 0.62) / 0.3) * 1.2; P.ringA = q > 0.62 ? 1 - ease((q - 0.62) / 0.3) : 0;
    },
    still(P) { P.sx *= 1.1; P.sy *= 0.9; P.glow = 0.9; },
  },
  headbang: {
    act(P, q, bt) {
      const e = env(q), hit = Math.max(0, 1 - frac(bt * 2) * 3) * e;
      P.ry = 8 * hit; P.rs = 1 - 0.05 * hit; P.dy += 3 * hit; P.domeR = 6 * hit; P.arms = [165, 165];
    },
    still(P) { P.ry = 8; P.arms = [165, 165]; },
  },
  dizzy: {
    act(P, q) {
      const e = env(q);
      if (q < 0.4) P.sx *= Math.cos(ease(q / 0.4) * Math.PI * 6);
      P.rot += Math.sin(q * 20) * 12 * (1 - q) * e; P.rr = Math.sin(q * 14) * 20 * e; P.spark = q > 0.35 ? e : 0;
    },
    still(P) { P.rot += 12; P.rr = 20; P.spark = 0.9; },
  },
  hype: {
    act(P, q, bt) {
      const e = env(q), p = frac(bt), arm = 175 - 12 * Math.max(0, 1 - p * 4);
      P.arms = [arm, arm]; P.dy -= bump(p) * 14 * e; P.sy *= 1 - 0.06 * Math.max(0, 1 - p * 5) * e; P.glow = 0.5 + 0.4 * e;
      if (q < 0.6) P.confetti = q * 3;
    },
    still(P) { P.arms = [175, 175]; P.glow = 0.9; },
  },
};

/** What a reaction does: act it out as a motion with a badge, shine the saucer's beam, or dash it across the sky. */
export type ReactionKind = "motion" | "beam" | "flyby";

/** The reaction's kind. A name this app does not know is the Alien reaction, as `reactionInfo` does. */
export function kindOf(name: string): ReactionKind {
  return name === "tractorBeam" ? "beam" : name === "flyby" ? "flyby" : "motion";
}

/** The motion for `name`, or the Alien's for a name this app does not know or a scene. */
export function motionOf(name: string): Motion {
  return Object.hasOwn(MOTIONS, name) ? MOTIONS[name as MotionName] : MOTIONS.alien;
}

/** The pose a reaction gives at `now`, `q` of the way through, or its still pose. Poses `P` in place. */
export function react(P: Pose, name: string, q: number, bt: number, moving: boolean): void {
  const m = motionOf(name);
  if (moving) m.act(P, clamp01(q), bt);
  else m.still(P);
}

/** How strongly the tractor beam shines `left` ms before it ends, of `REACT_MS`: it fades in and out over 400 ms. */
export const beamAt = (left: number, moving: boolean): number =>
  moving ? Math.max(0, Math.min(1, left / 400, (REACT_MS - left) / 400)) * 0.9 : 0.85;

/** The flyby's speed trail `left` ms before it ends, over its 2.2 s. */
export const trailAt = (left: number, moving: boolean): number => (moving ? Math.max(0, Math.min(1, left / 500)) : 0.9);
