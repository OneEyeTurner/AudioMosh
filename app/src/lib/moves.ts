// The showpiece moves: five uncommon, five rare and nine legendary, each a registry entry. A move
// runs on a member's own saucer: `pose` writes the saucer's pose `b` beats into the move, `L`
// beats long; `still` is its pose under reduced motion, held for the move's length with its emote
// and name. A showpiece rolls its rarity first, so the nine legendary moves together stay 1 in 16
// showpieces however many there are (see `dance.ts`). A new move is one more entry here. This
// module has no Svelte or Tauri imports, so `node --test` runs `moves.test.ts`.
import { bump, clamp01, ease, type Pose } from "./pose.ts";

export type Rarity = "uncommon" | "rare" | "legendary";
export const RARITIES: readonly Rarity[] = ["uncommon", "rare", "legendary"];
/** `odds`: the share of showpieces that roll the rarity. `coolS`: how long a move of it rests after it plays. */
export const RARITY: Readonly<Record<Rarity, { odds: number; coolS: number }>> = {
  uncommon: { odds: 10 / 16, coolS: 30 },
  rare: { odds: 5 / 16, coolS: 60 },
  legendary: { odds: 1 / 16, coolS: 150 },
};

/** What a move knows about the saucer it moves: which way it faces (toward the room's middle) and
 * whether it is the performer or the crew of a move that takes two. */
export interface MoveCtx {
  dir: number;
  role: "perform" | "crew" | null;
}

export interface Move {
  id: string;
  name: string;
  rarity: Rarity;
  /** How long it runs, in beats, before `beatsFor` fits it to the tempo. */
  beats: number;
  emote: string;
  /** What it does, as the tables say it. */
  what: string;
  /** What its reduced-motion pose shows. */
  stillText: string;
  /** Takes a second saucer, which docks with the performer. */
  crew?: boolean;
  pose(P: Pose, b: number, L: number, c: MoveCtx): void;
  still(P: Pose, c: MoveCtx): void;
}

export const MOVES: readonly Move[] = [
  { id: "warp", name: "Warp Hop", rarity: "uncommon", beats: 4, emote: "✨",
    what: "Blinks out, pops up a saucer away, and blinks back, in a shower of sparkles.", stillText: "See-through, in sparkles.",
    pose(P, b, _L, c) {
      // Each blink stretches the saucer into a streak, and it comes out of the streak somewhere else.
      const streak = 1 - Math.min(clamp01(Math.abs(b - 1) * 3), clamp01(Math.abs(b - 3) * 3));
      P.alpha = 1 - 0.65 * streak; P.sx = 1 + 1.2 * streak; P.sy = 1 - 0.8 * streak; P.dx = b >= 1 && b < 3 ? 64 * c.dir : 0;
      P.spark = Math.max(bump(b - 0.5), bump(b - 2.5));
    },
    still(P) { P.alpha = 0.55; P.spark = 1; } },
  { id: "dome", name: "Dome Pop", rarity: "uncommon", beats: 4, emote: "🎉",
    what: "The dome flies off like a bottle cap, the alien jumps up in confetti, and the lid lands back on.", stillText: "Lid up, arms up, confetti.",
    pose(P, b) {
      const up = bump(b / 3);
      P.domeY = -38 * up; P.domeR = 30 * Math.sin(b * 2.1) * up; P.ry = -12 * up; P.arms = [165, 165];
      P.confetti = b > 0.5 ? (b - 0.5) / 2.2 : -1; P.sy = 1 - 0.1 * bump(b - 3);
    },
    still(P) { P.domeY = -16; P.ry = -6; P.arms = [165, 165]; P.confetti = 0.45; } },
  { id: "crop", name: "Crop Circle", rarity: "uncommon", beats: 6, emote: "🌾",
    what: "Sinks low and spins twice, drawing a glowing ring underneath.", stillText: "Glowing ring underneath.",
    pose(P, b, L) {
      P.dy += 26 * ease(b) * (1 - ease(b - (L - 1)));
      P.sx = Math.cos(ease((b - 0.5) / (L - 1.5)) * Math.PI * 4);
      P.ring = ease(b / 4); P.ringA = clamp01(b) * clamp01(L - b);
    },
    still(P) { P.ring = 1; P.ringA = 0.9; } },
  { id: "peek", name: "Peekaboo", rarity: "uncommon", beats: 5, emote: "🙈",
    what: "Ducks down into its saucer, then pops up three times to wave, higher each time.", stillText: "Peeking over the rim.",
    pose(P, b, L) {
      const n = Math.floor(b - 1), pop = n >= 0 && n < 3 ? bump(b - 1 - n) * [36, 46, 58][n] : 0;
      P.duck = true; P.ry = 34 * ease(b / 0.7) * (1 - ease(b - (L - 1))) - pop;
      P.arms = [150 + 25 * Math.sin(b * Math.PI * 4), 25];
    },
    still(P) { P.duck = true; P.ry = 4; P.arms = [165, 25]; } },
  { id: "pogo", name: "Beam Pogo", rarity: "uncommon", beats: 5, emote: "🦘",
    what: "Bounces on its own beam like a pogo stick, higher on every beat, with a flash of light at each landing.", stillText: "Hovering high on its beam.",
    pose(P, b, L) {
      const n = Math.floor(b), p = b - n, land = Math.max(0, 1 - p * 4);
      P.dy -= (n < L - 1 ? 12 + 8 * n : 0) * Math.sin(Math.PI * p);
      P.beam = 0.9 * land; P.sy = 1 - 0.14 * land; P.sx = 1 + 0.08 * land; P.arms = [140, 140];
    },
    still(P) { P.dy = -18; P.beam = 0.85; P.arms = [140, 140]; } },
  { id: "gravity", name: "Gravity Flip", rarity: "rare", beats: 5, emote: "🙃",
    what: "Flips upside down and hangs there, arms out, then flips back.", stillText: "Upside down, arms out.",
    pose(P, b, L) {
      P.rot = 180 * (ease(b) - ease(b - (L - 1)));
      P.dy -= 16 * (bump(b) + bump(b - (L - 1))); P.arms = [170, 170];
    },
    still(P) { P.rot = 180; P.arms = [170, 170]; } },
  { id: "moon", name: "Moon Orbit", rarity: "rare", beats: 6, emote: "🌙",
    what: "The alien climbs out and circles its own saucer once, like a moon, then drops back in.", stillText: "Alien sits beside its dome.",
    pose(P, b, L) {
      const out = ease(b) * (1 - ease(b - (L - 1))), a = clamp01((b - 1) / (L - 2)) * Math.PI * 2;
      P.rx = 56 * Math.sin(a) * out; P.ry = (22 - 40 * Math.cos(a)) * out; P.rs = 1 - 0.15 * out; P.rr = (a * 180) / Math.PI;
      P.arms = [120, 120];
    },
    still(P) { P.rx = 46; P.ry = -10; P.rs = 0.85; P.arms = [120, 120]; } },
  { id: "limbo", name: "Tractor Limbo", rarity: "rare", beats: 7, emote: "🕺",
    what: "Switches on its beam and leans back a little further on every beat, then snaps upright.", stillText: "Leaning back, beam on.",
    pose(P, b, L) {
      const lean = Math.min(4, Math.max(0, b - 1)), steps = Math.floor(lean) + ease(lean - Math.floor(lean));
      const back = ease((b - (L - 2)) * 2);
      P.rot = -11 * steps * (1 - back); P.dy += 3 * steps * (1 - back) - 18 * bump(b - (L - 2));
      P.beam = clamp01(b) * (1 - back); P.arms = [150, 150];
    },
    still(P) { P.rot = -33; P.beam = 0.85; P.arms = [150, 150]; } },
  { id: "nova", name: "Supernova", rarity: "rare", beats: 5, emote: "💥",
    what: "Glows brighter on every beat until it bursts in a ring of light.", stillText: "Ring of light around it.",
    pose(P, b, L) {
      const charge = Math.min(b, L - 1), n = Math.floor(charge), burst = clamp01(b - (L - 1));
      P.glow = Math.min(1, 0.35 + 0.17 * charge) * (1 - burst) + 0.3 * burst;
      P.sx = P.sy = 1 + 0.04 * n + (burst ? 0.2 * bump(burst) : 0.05 * Math.exp(-(charge - n) * 5));
      P.nova = ease(burst); P.novaA = burst ? 1 - burst : 0; P.spark = bump(burst);
    },
    still(P) { P.nova = 0.6; P.novaA = 0.6; P.glow = 1; P.spark = 0.8; } },
  { id: "loop", name: "Loop-de-Loop", rarity: "rare", beats: 6, emote: "🎢",
    what: "Flies a full loop in the air, upside down at the top, in a burst of sparkles.", stillText: "Upside down at the top of the loop, in sparkles.",
    pose(P, b, L, c) {
      const a = ease((b - 0.5) / (L - 1)) * Math.PI * 2;
      P.dx = 38 * Math.sin(a) * c.dir; P.dy -= 38 * (1 - Math.cos(a)); P.rot = (-a * 180 * c.dir) / Math.PI;
      P.spark = bump((a / (Math.PI * 2) - 0.25) * 2); P.arms = [120, 120];
    },
    still(P) { P.dy = -76; P.rot = 180; P.spark = 0.7; P.arms = [120, 120]; } },
  { id: "cow", name: "Cow Lift", rarity: "legendary", beats: 7, emote: "🐄",
    what: "Beams up a cow, spins it once in the light, and sets it gently back down.", stillText: "A cow halfway up the beam.",
    pose(P, b, L) {
      P.beam = clamp01(b) * clamp01(L - b);
      P.cowY = -66 * ease((b - 1) / 3) * (1 - ease((b - 5) / 1.5)); P.cowR = 360 * ease(b - 4); P.cow = clamp01(b * 2) * clamp01((L - b) * 2);
      P.arms = [150 + 15 * Math.sin(b * Math.PI * 2), 150 - 15 * Math.sin(b * Math.PI * 2)];
    },
    still(P) { P.beam = 0.8; P.cow = 1; P.cowY = -35; } },
  { id: "mother", name: "Mothership", rarity: "legendary", beats: 7, emote: "🛸", crew: true,
    what: "Takes two: a second saucer flips over and docks hull to hull, they glow as one giant ship, then split.", stillText: "Both saucers glow at full.",
    pose(P, b, L, c) {
      const on = ease(b) * (1 - ease(b - (L - 1)));
      P.sx = P.sy = 1 + 0.35 * on; P.glow = 0.3 + 0.7 * on;
      if (c.role === "crew") P.rot = 180 * on;
      else P.beam = bump((b - 1) / (L - 2)) * 0.8;
    },
    still(P) { P.glow = 1; } },
  { id: "hole", name: "Black Hole", rarity: "legendary", beats: 8, emote: "🕳️",
    what: "Opens a black hole under itself, spirals in and vanishes for a beat, then bursts back out in a ring of light.", stillText: "Half its size, tipping into a black hole.",
    pose(P, b, L) {
      P.hole = ease(b / 1.5) * (1 - ease(b - (L - 1))); P.holeR = -b * 40;
      const inK = ease((b - 1) / 2.5), out = ease((b - 4.5) / 1.5), k = b < 4.5 ? inK : 1 - out;
      P.br = 720 * inK; P.bs = 1 - 0.9 * k + 0.15 * bump(out); P.by = 58 * k;
      P.ba = b >= 3.5 && b < 4.5 ? 0 : 1 - 0.3 * k; P.arms = [170, 170];
      if (b >= 4.5) { P.nova = ease(b - 4.5); P.novaA = clamp01(1 - (b - 4.5)); P.spark = bump(b - 4.5); }
    },
    still(P) { P.hole = 1; P.bs = 0.55; P.by = 30; P.br = -20; P.arms = [170, 170]; } },
  { id: "rings", name: "Ring World", rarity: "legendary", beats: 7, emote: "🪐",
    what: "Grows a planet's glittering rings and spins inside them like a world of its own.", stillText: "Inside a planet's glittering rings.",
    pose(P, b, L) {
      P.orbit = ease(b / 1.2) * (1 - ease(b - (L - 1))); P.orbitT = -b * 30; P.dy -= 10 * P.orbit;
      P.bsx = Math.cos(ease((b - 1) / (L - 2)) * Math.PI * 4);
      P.glow = 0.4 + 0.5 * P.orbit; P.spark = 0.5 * P.orbit * (0.5 + 0.5 * Math.sin(b * Math.PI * 2)); P.arms = [100, 100];
    },
    still(P) { P.orbit = 1; P.glow = 0.9; P.spark = 0.4; P.arms = [100, 100]; } },
  { id: "meteor", name: "Meteor Dodge", rarity: "legendary", beats: 8, emote: "🌠",
    what: "Three meteors streak past on the beat: it hops over one, ducks under the next, hops the last, then spins in relief.", stillText: "Hopping over a passing meteor.",
    pose(P, b) {
      const lanes = [[1, 1, 88, -30], [2.75, -1, 14, 28], [4.5, 1, 90, -36]];
      for (const [at, side, y, dodge] of lanes) {
        const q = b - at;
        if (q < 0 || q >= 1) continue;
        P.meteor = q; P.mSide = side; P.mx = side > 0 ? -90 + 300 * q : 210 - 300 * q; P.my = y;
        P.by = dodge * bump(q); P.arms = [165, 165];
      }
      P.bsx = Math.cos(ease((b - 6) / 1.5) * Math.PI * 2);
    },
    still(P) { P.meteor = 0.4; P.mSide = 1; P.mx = 30; P.my = 88; P.by = -28; P.arms = [165, 165]; } },
  { id: "disco", name: "Disco Ball", rarity: "legendary", beats: 8, emote: "🪩",
    what: "Lowers a mirror ball on a cord and sends spots of colored light sweeping round on every beat.", stillText: "Disco ball out, spots of light around it.",
    pose(P, b, L) {
      const n = Math.floor(b), p = b - n;
      P.disco = ease(b / 1.2) * (1 - ease(b - (L - 1))); P.discoR = b * 90;
      P.spots = P.disco * (0.45 + 0.55 * Math.exp(-p * 4)); P.glow = 0.4 + 0.5 * Math.exp(-p * 4);
      P.dy -= 5 * Math.sin(Math.PI * p); P.beam = 0.35 * P.disco; P.arms = n % 2 ? [170, 40] : [40, 170];
    },
    still(P) { P.disco = 1; P.spots = 0.9; P.beam = 0.35; P.arms = [170, 40]; } },
  { id: "clone", name: "Triple Clone", rarity: "legendary", beats: 7, emote: "🧬",
    what: "Splits into three saucers that dance in step, then snaps back into one.", stillText: "Three saucers side by side.",
    pose(P, b, L) {
      const n = Math.floor(b), p = b - n;
      P.clone = ease(b) * (1 - ease(b - (L - 1))); P.spark = bump(b) + bump(b - (L - 1));
      if (b > 1 && b < L - 1) { P.dy -= 10 * Math.sin(Math.PI * p); if (n % 2 === 0) P.bsx = Math.cos(ease(p) * Math.PI * 2); }
      P.arms = n % 2 ? [150, 150] : [60, 60];
    },
    still(P) { P.clone = 1; P.arms = [150, 150]; } },
  { id: "mega", name: "Mega Alien", rarity: "legendary", beats: 7, emote: "👽",
    what: "The dome flies off and the alien grows to nearly three times its size, waves at the room, and shrinks back in.", stillText: "A giant alien waving over its saucer.",
    pose(P, b, L) {
      const big = ease((b - 0.5) / 1.2) * (1 - ease((b - (L - 1.8)) / 1.2)), lid = ease(b / 0.8) * (1 - ease(b - (L - 1)));
      P.domeY = -110 * lid; P.domeR = 40 * lid; P.rs = 1 + 1.6 * big; P.ry = -21 * (P.rs - 1);
      P.arms = [150 + 30 * Math.sin(b * Math.PI * 2), 150 - 30 * Math.sin(b * Math.PI * 2)]; P.sy = 1 - 0.08 * bump(b - (L - 1));
    },
    still(P) { P.rs = 2.2; P.ry = -21 * 1.2; P.domeY = -100; P.domeR = 30; P.arms = [175, 130]; } },
  { id: "hyper", name: "Hyperdrive", rarity: "legendary", beats: 7, emote: "🚀",
    what: "Charges up, shaking, rockets straight out of the top of the window, then drops back in on a streak of light.", stillText: "Glowing at full, a streak of light under it.",
    pose(P, b) {
      const H = 900, charge = clamp01(b / 1.5), up = clamp01((b - 1.5) / 0.8), down = clamp01((b - 3.5) / 1.6);
      P.arms = [175, 175];
      if (b < 1.5) { P.dx = Math.sin(b * 60) * 2.5 * charge; P.sy = 1 - 0.12 * charge; P.glow = 0.4 + 0.6 * charge; }
      else if (b < 3.5) { P.dy -= H * up * up; P.streak = up > 0 && up < 1 ? 1 : 0; P.sy = 1 + 0.3 * up; P.sx = 1 - 0.2 * up; }
      else { P.dy -= H * (1 - down) ** 2; P.streak = down < 1 ? 1 : 0; P.streakUp = true; P.sy = 1 - 0.15 * bump((b - 5.1) / 0.6); }
    },
    still(P) { P.glow = 1; P.streak = 0.9; P.arms = [175, 175]; } },
];

/** The move `id` names, or undefined. */
export const moveById = (id: string): Move | undefined => MOVES.find((m) => m.id === id);

/** Moves last 2 to 4 seconds whatever the tempo: `mv.beats`, held between the beats that fit in
 * those seconds at `beatMs` a beat. */
export const beatsFor = (mv: Move, beatMs: number): number =>
  Math.max(Math.ceil(2000 / beatMs), Math.min(Math.floor(4000 / beatMs), mv.beats));

/** A move's share of all showpieces: its rarity's odds divided among the rarity's moves. */
export const shareOf = (mv: Move): number => RARITY[mv.rarity].odds / MOVES.filter((o) => o.rarity === mv.rarity).length;
