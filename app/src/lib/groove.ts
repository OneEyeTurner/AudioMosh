// The song's mood and beat, from the seven stage levels this app hears (`stage://levels`, 0 to 255
// a band, bass first, about 30 a second). This is #153's `Groove`. Nothing here travels: every app
// hears the same stage, so every screen follows the same beats. It reads each message as it comes,
// with that message's own time, and smooths over time, not over messages or frames, so it hears
// the same song whatever the rate. This module has no Svelte or Tauri imports, so `node --test`
// runs `groove.test.ts`.

/** What the music is doing at one message. */
export interface Beat {
  /** 0 to 1: how loud the whole song is, smoothed over about a quarter of a second. */
  energy: number;
  /** 0 to 1: the two lowest bands, unsmoothed. */
  bass: number;
  /** True for the message a kick lands in. */
  hit: boolean;
  /** Kicks heard since the groove started. */
  count: number;
  /** True for the message the song jumps from quiet to loud. */
  drop: boolean;
}

/** The energy's time constant, in seconds. */
export const ENERGY_S = 0.27;
/** The time constant of the bass's mean rise, which a kick must beat, in seconds: 5% a message at
 * 30 messages a second. */
export const FLUX_S = 0.65;
/** Kicks closer than this are one kick. */
export const HIT_GAP_MS = 260;
/** Below this energy the song is quiet. */
export const QUIET = 0.15;
/** Past this energy within `DROP_WINDOW_MS` of quiet, the song drops, at most once in `DROP_COOLDOWN_MS`. */
export const LOUD = 0.19;
export const DROP_WINDOW_MS = 2500;
export const DROP_COOLDOWN_MS = 8000;
/** The beat period until two kicks measure one: 120 beats a minute. */
export const START_PERIOD_MS = 500;
/** A beat period outside this range is a pause or a stray kick, not the tempo. */
const PERIOD_RANGE_MS = [300, 1500] as const;
/** The phase stops just short of a whole beat, so a kick that does not come never counts one. */
const HOLD = 0.999;

export class Groove {
  #at: number | null = null;
  #energy = 0;
  #prevBass = 0;
  #flux = 0.02;
  #lastHit = -Infinity;
  #period: number | null = null;
  #count = 0;
  #quietAt = -Infinity;
  #dropAt = -Infinity;

  /** Reads one levels message heard at `now`, in ms. */
  feed(levels: readonly number[], now: number): Beat {
    const band = (i: number) => (levels[i] ?? 0) / 255;
    const bass = (band(0) + band(1)) / 2;
    const all = levels.reduce((s, l) => s + l, 0) / (255 * Math.max(1, levels.length));
    const dt = this.#at === null ? 0 : Math.max(0, now - this.#at) / 1000;
    this.#at = now;
    const smooth = (s: number) => 1 - Math.exp(-dt / s);
    this.#energy += (all - this.#energy) * smooth(ENERGY_S);

    // A kick is the bass rising well past how much it rises on average.
    const rise = Math.max(0, bass - this.#prevBass);
    this.#prevBass = bass;
    this.#flux += (rise - this.#flux) * smooth(FLUX_S);
    const hit = rise > this.#flux * 2.2 + 0.05 && now - this.#lastHit > HIT_GAP_MS;
    if (hit) {
      this.#measure(now - this.#lastHit);
      this.#lastHit = now;
      this.#count++;
    }

    if (this.#energy < QUIET) this.#quietAt = now;
    const drop = this.#energy > LOUD && now - this.#quietAt < DROP_WINDOW_MS && now - this.#dropAt > DROP_COOLDOWN_MS;
    if (drop) this.#dropAt = now;
    return { energy: this.#energy, bass, hit, count: this.#count, drop };
  }

  /** Takes the gap between two kicks into the beat period. A gap that spans two or more beats, a
   * kick the detector missed, counts as that many. */
  #measure(gap: number) {
    const [min, max] = PERIOD_RANGE_MS;
    const spans = this.#period === null || gap < this.#period * 1.75 ? 1 : Math.round(gap / this.#period);
    const one = gap / spans;
    if (one < min || one > max) return;
    this.#period = this.#period === null ? one : this.#period + (one - this.#period) * 0.3;
  }

  get energy(): number {
    return this.#energy;
  }

  get count(): number {
    return this.#count;
  }

  /** The recent time between kicks, in ms. */
  get period(): number {
    return this.#period ?? START_PERIOD_MS;
  }

  /** How far into the current beat `now` is, 0 at a kick and just under 1 at most: the time since
   * the last kick over the recent beat period. */
  phase(now: number): number {
    return Math.min(HOLD, Math.max(0, now - this.#lastHit) / this.period);
  }

  /** The beat position at `now`: the kicks heard plus the phase. It never goes back. Null until
   * the first kick, as on a held tone or a song's quiet intro: there is no beat to be in yet. */
  beats(now: number): number | null {
    return this.#count === 0 ? null : this.#count + this.phase(now);
  }
}
