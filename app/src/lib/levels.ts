// The stage bars as pure functions: how tall each bar stands, when the page asks the backend for
// levels, and the hue the song's art lends them. `StageCard.svelte` applies them.

export const BARS = 7;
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

/** The page asks for levels only while the bars move and someone can see them: the stage plays,
 * motion is allowed, the window shows and Settings does not cover the room. */
export function wantLevels(playing: boolean, reduce: boolean, visible: boolean, settingsOpen: boolean): boolean {
  return playing && !reduce && visible && !settingsOpen;
}

/** The hue, 0 to 359, of the vivid pixels of art given as RGBA bytes, or null when the art is
 * too gray or too dark to lend one. Each pixel weighs by its saturation times its brightness, and
 * hues average as angles, so red at both ends of the circle stays red. */
export function artHue(rgba: ArrayLike<number>): number | null {
  let x = 0;
  let y = 0;
  let weight = 0;
  const pixels = Math.floor(rgba.length / 4);
  for (let p = 0; p < pixels; p++) {
    const r = rgba[4 * p] / 255;
    const g = rgba[4 * p + 1] / 255;
    const b = rgba[4 * p + 2] / 255;
    const max = Math.max(r, g, b);
    const chroma = max - Math.min(r, g, b);
    if (chroma === 0) continue;
    const h = max === r ? ((g - b) / chroma + 6) % 6 : max === g ? (b - r) / chroma + 2 : (r - g) / chroma + 4;
    // Saturation (chroma / max) times brightness (max) is the chroma.
    const angle = (h / 6) * 2 * Math.PI;
    x += chroma * Math.cos(angle);
    y += chroma * Math.sin(angle);
    weight += chroma;
  }
  // Too little color on average, or colors that cancel out, lend no hue.
  if (pixels === 0 || weight / pixels < 0.12 || Math.hypot(x, y) < 0.5 * weight) return null;
  return Math.round(((Math.atan2(y, x) * 180) / Math.PI + 360) % 360) % 360;
}
