// Appearance as pure functions: which theme and motion apply, how large the page is, and the
// contrast arithmetic `appearance.test.ts` checks `app.css` with. `App.svelte` applies them.

import type { Motion, TextSize, Theme } from "./settings";

/** The theme `app.css` shows. System follows the system's light or dark setting. */
export function resolveTheme(t: Theme, systemLight: boolean): "light" | "dark" {
  return t === "system" ? (systemLight ? "light" : "dark") : t;
}

/** Whether animations stop. System follows the system's reduced motion setting. */
export function resolveMotion(m: Motion, systemReduce: boolean): "reduce" | "full" {
  return m === "system" ? (systemReduce ? "reduce" : "full") : m;
}

/** The webview's zoom for each text size. The window's minimum size, 640 by 520, is about 556
 * by 452 at large, where the room's one-column layout still fits. */
export const ZOOM: Record<TextSize, number> = { normal: 1, large: 1.15 };

/** An sRGB color: `#rrggbb`, or `rgba(r, g, b, a)` drawn over `under`. */
export function rgb(color: string, under?: [number, number, number]): [number, number, number] {
  const hex = color.match(/^#([0-9a-f]{6})$/i);
  if (hex) return [0, 2, 4].map((i) => parseInt(hex[1].slice(i, i + 2), 16)) as [number, number, number];
  const m = color.match(/^rgba?\(\s*(\d+),\s*(\d+),\s*(\d+)(?:,\s*([\d.]+))?\s*\)$/);
  if (!m) throw new Error(`not a color: ${color}`);
  const c = [Number(m[1]), Number(m[2]), Number(m[3])];
  const a = m[4] === undefined ? 1 : Number(m[4]);
  if (a < 1 && !under) throw new Error(`a translucent color needs a background: ${color}`);
  return c.map((v, i) => Math.round(v * a + (under ? under[i] : 0) * (1 - a))) as [number, number, number];
}

/** WCAG 2 relative luminance. */
export function luminance([r, g, b]: [number, number, number]): number {
  const lin = (v: number) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** WCAG 2 contrast ratio, 1 to 21. */
export function contrast(a: [number, number, number], b: [number, number, number]): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}
