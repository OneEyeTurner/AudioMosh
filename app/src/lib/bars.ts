// The stage bars' four styles as pure functions: which style comes next, where the peak caps ride,
// the wave's path, and the calm frame each style holds under reduced motion. `StageBars.svelte`
// draws them from the heights `levels.ts` works out.

import { BARS, CALM } from "./levels.ts";

export const BAR_STYLES = ["bars", "mirror", "peaks", "wave"] as const;
export type BarStyle = (typeof BAR_STYLES)[number];

/** The style after `s`, wrapping around: what the style button does. */
export function nextStyle(s: BarStyle): BarStyle {
  return BAR_STYLES[(BAR_STYLES.indexOf(s) + 1) % BAR_STYLES.length];
}

/** The label of each style, for the button's name. */
export const STYLE_LABEL: Record<BarStyle, string> = { bars: "Bars", mirror: "Mirror", peaks: "Peaks", wave: "Wave" };

/** How fast a peak cap falls, in bar heights a second. */
export const PEAK_FALL = 0.6;

/** The caps of the peaks style, one a bar: each jumps up to its bar and falls from there at
 * `PEAK_FALL`, `dtMs` after `prev`. With no `prev` the caps start on the bars. A cap never sinks
 * below its bar and never leaves 0 to 1. */
export function holdPeaks(prev: readonly number[] | null, heights: readonly number[], dtMs: number): number[] {
  const fall = (PEAK_FALL * Math.max(0, dtMs)) / 1000;
  return heights.map((h, i) => {
    const bar = unit(h);
    const held = prev?.[i];
    return held === undefined || !Number.isFinite(held) ? bar : Math.min(1, Math.max(bar, held - fall));
  });
}

/** Whether a cap still rides above its bar. A silent stage sends one frame of zeros and then none
 * (`levels.rs`), so while this holds the page moves the caps on each animation frame instead. */
export function capsFalling(caps: readonly number[] | null, heights: readonly number[] | null): boolean {
  return !!caps && !!heights && caps.some((c, i) => c > unit(heights[i]));
}

/** `v` held to 0 to 1, with anything not finite as 0. */
function unit(v: number): number {
  return Math.min(1, Math.max(0, Number.isFinite(v) ? v : 0));
}

/** A smooth SVG path through the bar heights, `w` wide and `h` tall, from the left edge to the
 * right, with a height of 1 at the top. Each point is a bar's height at an even spacing, joined by
 * a Catmull-Rom spline drawn as cubic Béziers, so the curve passes through every point and never
 * kinks. Close it down to the floor for the filled area. */
export function wavePath(heights: readonly number[], w: number, h: number): string {
  const pts = heights.map((v, i) => [(i * w) / Math.max(1, heights.length - 1), h * (1 - unit(v))]);
  if (pts.length === 0) return "";
  const n = (v: number) => v.toFixed(2);
  let d = `M${n(pts[0][0])},${n(pts[0][1])}`;
  for (let i = 0; i < pts.length - 1; i++) {
    const p0 = pts[Math.max(0, i - 1)];
    const p1 = pts[i];
    const p2 = pts[i + 1];
    const p3 = pts[Math.min(pts.length - 1, i + 2)];
    // The spline's tangent at each end of the segment, a sixth of the way to the neighbors' chord.
    const c1 = [p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6];
    const c2 = [p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6];
    // A curve never dips below the floor or above the top between two points.
    const y = (v: number) => Math.min(h, Math.max(0, v));
    d += ` C${n(c1[0])},${n(y(c1[1]))} ${n(c2[0])},${n(y(c2[1]))} ${n(p2[0])},${n(p2[1])}`;
  }
  return d;
}

/** What each style shows under reduced motion while the stage sounds: a still picture that reads
 * as that style, with no motion to settle. Bars and mirror hold the calm level; peaks holds its bars
 * with the caps above; wave holds a gentle hill. */
export const STILL: Record<BarStyle, { heights: readonly number[]; peaks: readonly number[] | null }> = {
  bars: { heights: Array<number>(BARS).fill(CALM), peaks: null },
  mirror: { heights: Array<number>(BARS).fill(CALM), peaks: null },
  peaks: { heights: Array<number>(BARS).fill(0.5), peaks: Array<number>(BARS).fill(0.7) },
  wave: { heights: [0.45, 0.6, 0.72, 0.78, 0.72, 0.6, 0.45], peaks: null },
};
