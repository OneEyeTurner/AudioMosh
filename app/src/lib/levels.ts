// The stage bars as pure functions: how tall each bar stands, and when the page asks the backend for
// levels. `StageBars.svelte` and `beat.svelte.ts` apply them.

export const BARS = 7;
/** The height of an idle bar, as a share of the full height. `StageBars.svelte` styles idle bars to match. */
export const IDLE = 0.12;
/** While the stage plays, a bar never drops below this, so seven bars still read as a meter. */
export const FLOOR = 0.08;
/** With reduced motion every bar holds this height while the stage plays: a calm level, no motion. */
export const CALM = 0.7;

/** Each bar's height from 0 to 1, bass first, or null for the idle look. `levels` is the last
 * `stage://levels` frame, 0 to 255 a band, or null before one came. */
export function barHeights(playing: boolean, reduce: boolean, levels: readonly number[] | null): number[] | null {
  if (!playing) return null;
  if (reduce) return Array<number>(BARS).fill(CALM);
  return Array.from({ length: BARS }, (_, i) => {
    const l = (levels?.[i] ?? 0) / 255;
    return Number.isFinite(l) ? Math.min(1, Math.max(FLOOR, l)) : FLOOR;
  });
}

/** The page asks for levels only while the stage bars or a moving on-stage mark move and someone
 * can see them: the stage plays, motion is allowed and the window shows, and either Settings does
 * not cover the room or it shows the mark picker (`markPicker`), whose previews move with the stage. */
export function wantLevels(playing: boolean, reduce: boolean, visible: boolean, settingsOpen: boolean, markPicker: boolean): boolean {
  return playing && !reduce && visible && (!settingsOpen || markPicker);
}
