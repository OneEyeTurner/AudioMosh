// Appearance as pure functions: which theme and motion apply, how large the page is, and the
// contrast arithmetic `appearance.test.ts` checks `app.css` with. `App.svelte` applies them.

import type { Motion, TextSize, Theme } from "./settings";
import { INK } from "./look.ts";
import { GOLD } from "./markArt.ts";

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

export type RGB = [number, number, number];

/** An sRGB color: `#rrggbb`, or `rgba(r, g, b, a)` drawn over `under`. */
export function rgb(color: string, under?: RGB): RGB {
  const hex = color.match(/^#([0-9a-f]{6})$/i);
  if (hex) return [0, 2, 4].map((i) => parseInt(hex[1].slice(i, i + 2), 16)) as RGB;
  const m = color.match(/^rgba?\(\s*(\d+),\s*(\d+),\s*(\d+)(?:,\s*([\d.]+))?\s*\)$/);
  if (!m) throw new Error(`not a color: ${color}`);
  const c = [Number(m[1]), Number(m[2]), Number(m[3])];
  const a = m[4] === undefined ? 1 : Number(m[4]);
  if (a < 1 && !under) throw new Error(`a translucent color needs a background: ${color}`);
  return c.map((v, i) => Math.round(v * a + (under ? under[i] : 0) * (1 - a))) as RGB;
}

/** WCAG 2 relative luminance. */
export function luminance([r, g, b]: RGB): number {
  const lin = (v: number) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** WCAG 2 contrast ratio, 1 to 21. */
export function contrast(a: RGB, b: RGB): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** The tokens of one theme and accent, as `app.css` and `theme.ts` write them: `--name` to a CSS
 * color, or for `--live-soft` a gradient of two `rgba()` stops. */
export type Tokens = Record<string, string>;

/** The WCAG AA rules every theme and accent must meet, the same for the colors in `app.css` and
 * the ones `theme.ts` draws from album art. `at` names the combination for the messages. Returns
 * one line for each failed rule, so an empty list passes. `t` holds every token of the theme.
 * `extra` names more grounds, such as the darkest and lightest color a cover's ground can reach
 * under its rows, that every text rule is checked on as well. */
export function contrastFails(at: string, t: Tokens, extra: Record<string, RGB> = {}): string[] {
  const fails: string[] = [];
  const need = (what: string, fg: RGB, bg: RGB, min: number) => {
    const r = contrast(fg, bg);
    if (r < min) fails.push(`${at} ${what}: ${r.toFixed(2)} < ${min}`);
  };
  const c = (k: string) => rgb(t[k]);
  // Each stop of the soft gradient that marks the stage, a live share and you, over a card.
  const soft = [...t["--live-soft"].matchAll(/rgba\([^)]+\)/g)].map((m) => rgb(m[0], c("--surface")));
  if (soft.length !== 2) return [`${at} --live-soft has ${soft.length} stops, not 2`];
  const grounds = { bg: c("--bg"), surface: c("--surface"), "surface-2": c("--surface-2"), "live-soft": soft[0], "live-soft end": soft[1], ...extra };
  for (const [name, bg] of Object.entries(grounds)) {
    for (const k of ["--text", "--muted", "--accent-text", "--red-text", "--green-text"]) need(`${k} on ${name}`, c(k), bg, 4.5);
    need(`--focus on ${name}`, c("--focus"), bg, 3);
  }
  for (const [name, bg] of Object.entries(extra)) {
    need(`--amber-text on ${name}`, c("--amber-text"), bg, 4.5);
    need(`--amber-text on --amber-bg over ${name}`, c("--amber-text"), rgb(t["--amber-bg"], bg), 4.5);
  }
  // Buttons and selected choices draw white text on these.
  for (const k of ["--accent-strong", "--accent-deep", "--red-strong"]) need(`white on ${k}`, [255, 255, 255], c(k), 4.5);
  for (const k of ["--surface", "--bg"]) need(`--amber-text on --amber-bg over ${k}`, c("--amber-text"), rgb(t["--amber-bg"], c(k)), 4.5);
  need("--accent border on --surface", c("--accent"), c("--surface"), 3);
  // The on-stage marks that say who is on stage must read at 16 to 24 px where they sit, on the
  // stage, on a member's row and on the turn line. The ring and the Mini EQ's edge are
  // `--accent-text`, which the text rules above hold on every ground. The EQ's white bars sit on its strong accent, and the
  // star is gold outlined in ink, whichever reads more.
  // The turn line's Now pill tints the surface with 10% of the member's skin, which may be any
  // color, so the pill's lightest and darkest grounds bound every skin.
  const pill = { "turn line, lightest": rgb("rgba(255, 255, 255, 0.1)", c("--surface")), "turn line, darkest": rgb("rgba(0, 0, 0, 0.1)", c("--surface")) };
  for (const [name, bg] of Object.entries(pill)) need(`mark ring --accent-text on ${name}`, c("--accent-text"), bg, 3);
  for (const [name, bg] of Object.entries({ ...grounds, ...pill })) {
    const star = [rgb(GOLD), rgb(INK)].reduce((a, b) => (contrast(a, bg) >= contrast(b, bg) ? a : b));
    need(`mark star on ${name}`, star, bg, 3);
  }
  need("mark Mini EQ bars white on --accent-strong", [255, 255, 255], c("--accent-strong"), 3);
  return fails;
}
