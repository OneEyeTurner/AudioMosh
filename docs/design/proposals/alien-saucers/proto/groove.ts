// How the aliens dance: from the seven stage levels each member already measures (`stage://levels`,
// 0 to 255 a band, bass first, about 30 a second). Nothing here travels: every app hears the same
// stage, so every screen dances to the same beats, each alien a little differently.

/** What the music is doing now. */
export interface Beat {
  /** 0 to 1: how loud the whole song is, smoothed over about a second. */
  energy: number;
  /** 0 to 1: the two lowest bands, unsmoothed. */
  bass: number;
  /** True on the frame a kick lands. */
  hit: boolean;
  /** Kicks heard since the music started. */
  count: number;
  /** True on the frame the song jumps from quiet to loud: everyone does a trick at once. */
  drop: boolean;
}

export class Groove {
  #energy = 0;
  #prevBass = 0;
  #flux = 0.02;
  #lastHit = -1e9;
  #count = 0;
  #quietAt = -1e9;
  #dropAt = -1e9;

  feed(levels: readonly number[], now: number): Beat {
    const band = (i: number) => (levels[i] ?? 0) / 255;
    const bass = (band(0) + band(1)) / 2;
    const all = levels.reduce((s, l) => s + l, 0) / (255 * Math.max(1, levels.length));
    this.#energy += (all - this.#energy) * 0.06;
    const rise = Math.max(0, bass - this.#prevBass);
    this.#prevBass = bass;
    this.#flux += (rise - this.#flux) * 0.05;
    const hit = rise > this.#flux * 2.2 + 0.05 && now - this.#lastHit > 260;
    if (hit) {
      this.#lastHit = now;
      this.#count++;
    }
    if (this.#energy < 0.25) this.#quietAt = now;
    const drop = this.#energy > 0.5 && now - this.#quietAt < 1500 && now - this.#dropAt > 8000;
    if (drop) this.#dropAt = now;
    return { energy: this.#energy, bass, hit, count: this.#count, drop };
  }

  reset() {
    this.#energy = this.#prevBass = 0;
    this.#count = 0;
  }
}

export type Arms = "rest" | "sway" | "wave" | "pump" | "raise";
export type Trick = "spin" | "flip" | "loop";
export const TRICKS: readonly Trick[] = ["spin", "flip", "loop"];
export const TRICK_MS: Record<Trick, number> = { spin: 700, flip: 800, loop: 1100 };

/** The arm move for the bar the alien is in: calmer songs sway, louder ones pump and raise. */
export function armsFor(energy: number, count: number, seed: number): Arms {
  if (energy < 0.08) return "rest";
  if (energy < 0.3) return "sway";
  if (energy > 0.62) return (Math.floor(count / 8) + seed) % 3 === 0 ? "pump" : "raise";
  return (Math.floor(count / 4) + seed) % 2 ? "wave" : "pump";
}

/** A trick on this kick, or none: each alien every 16 kicks, at its own kick of the 16. */
export function trickOn(count: number, seed: number): Trick | null {
  if ((count + seed * 5) % 16 !== 0) return null;
  return TRICKS[(Math.floor(count / 16) + seed) % TRICKS.length];
}

/** The arms' angles in degrees, left then right, at time `t` ms since the last kick. 0 hangs
 * down by the side, 180 points straight up. */
export function armAngles(move: Arms, t: number, now: number, seed: number): [number, number] {
  const kick = Math.max(0, 1 - t / 300); // 1 on the kick, 0 after 300 ms
  const s = Math.sin(now / 420 + seed);
  switch (move) {
    case "rest": return [20, 20];
    case "sway": return [45 + s * 18, 45 - s * 18];
    case "wave": return [40 + kick * 10, 140 + Math.sin(now / 110) * 25];
    case "pump": return [70 + kick * 90, 70 + kick * 90];
    case "raise": return [150 + s * 12 + kick * 10, 150 - s * 12 + kick * 10];
  }
}

/** The trick's offset at `p` (0 to 1 through it): a move, a turn in degrees and a horizontal flip. */
export function trickPose(trick: Trick, p: number): { dx: number; dy: number; turn: number; sx: number } {
  const e = p < 0.5 ? 2 * p * p : 1 - (-2 * p + 2) ** 2 / 2; // ease in and out
  switch (trick) {
    case "spin": return { dx: 0, dy: -Math.sin(p * Math.PI) * 10, turn: 0, sx: Math.cos(e * Math.PI * 2) };
    case "flip": return { dx: 0, dy: -Math.sin(p * Math.PI) * 26, turn: e * 360, sx: 1 };
    case "loop": {
      const a = e * Math.PI * 2;
      return { dx: Math.sin(a) * 26, dy: -(1 - Math.cos(a)) * 24, turn: e * 360, sx: 1 };
    }
  }
}
