// What the page knows of the stage's sound as pure functions: how a `stage://levels` payload is
// read, when it holds a beat, how tall each bar stands, and when the page asks the backend for
// levels. `levels.svelte.ts` owns the one subscription and applies them; `StageBars.svelte` and
// `StageVisual.svelte` read what it holds.

export const BARS = 7;
/** The height of an idle bar, as a share of the full height. `StageBars.svelte` styles idle bars to match. */
export const IDLE = 0.12;
/** While the stage plays, a bar never drops below this, so seven bars still read as a meter. */
export const FLOOR = 0.08;
/** With reduced motion every bar holds this height while the stage plays: a calm level, no motion. */
export const CALM = 0.7;

/** One `stage://levels` frame: the seven band levels from 0 to 1, bass first, and the engine's
 * beat counter, 0 to 255, which wraps. */
export interface Frame {
  bands: readonly number[];
  beats: number;
}

/** The frame in a `stage://levels` payload, or null when it is not one: exactly eight finite
 * numbers, seven band bytes and the counter. Each is held to 0 to 255, so a frame is never wider
 * than the engine's. */
export function parseFrame(payload: unknown): Frame | null {
  if (!Array.isArray(payload) || payload.length !== BARS + 1) return null;
  const bytes: number[] = [];
  for (const v of payload) {
    if (typeof v !== "number" || !Number.isFinite(v)) return null;
    bytes.push(Math.min(255, Math.max(0, v)));
  }
  return { bands: bytes.slice(0, BARS).map((b) => b / 255), beats: Math.round(bytes[BARS]) };
}

/** Whether `next` holds a beat: its counter differs from the frame before it, and it carries
 * sound. With no `prev`, the first frame after the page started asking, it only sets the
 * baseline, so it is never a beat. */
export function isBeat(prev: Frame | null, next: Frame): boolean {
  return prev !== null && prev.beats !== next.beats && next.bands.some((b) => b > 0);
}

/** How hard a beat hits, from 0.35 to 1: the bass in the frame that carried it. */
export function beatStrength(frame: Frame): number {
  return Math.min(1, Math.max(0.35, 0.35 + frame.bands[0] * 0.65));
}

/** How loud the stage is, from 0 to 1: the mean of the bands. */
export function loudness(bands: ArrayLike<number>): number {
  let sum = 0;
  for (let i = 0; i < bands.length; i++) sum += bands[i];
  return bands.length ? sum / bands.length : 0;
}

/** Each bar's height from 0 to 1, bass first, or null for the idle look. `bands` is the last
 * frame's, 0 to 1 a band, or null before one came. */
export function barHeights(playing: boolean, reduce: boolean, bands: readonly number[] | null): number[] | null {
  if (!playing) return null;
  if (reduce) return Array<number>(BARS).fill(CALM);
  return Array.from({ length: BARS }, (_, i) => {
    const l = bands?.[i] ?? 0;
    return Number.isFinite(l) ? Math.min(1, Math.max(FLOOR, l)) : FLOOR;
  });
}

/** The page asks for levels only while the stage moves something and someone can see it: the
 * stage sounds, motion is allowed, the window shows and Settings does not cover the room. */
export function wantLevels(sounding: boolean, reduce: boolean, visible: boolean, settingsOpen: boolean): boolean {
  return sounding && !reduce && visible && !settingsOpen;
}
