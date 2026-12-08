// Reading the card's colors. The root's `--mood-1`, `--mood-2` and `--border` are what the
// webview computes, so this reads the forms a webview writes them in. Pure, so `node --test` runs
// `color.test.ts`.

import { WHITE, mixc } from "./paint.ts";
import type { Rgb } from "./paint.ts";

const num = String.raw`(-?\d*\.?\d+(?:e[-+]?\d+)?)`;
const FUNC = new RegExp(String.raw`^rgba?\(\s*${num}(%?)\s*[,\s]\s*${num}(%?)\s*[,\s]\s*${num}(%?)\s*(?:[,/]\s*${num}%?\s*)?\)$`, "i");
const SRGB = new RegExp(String.raw`^color\(\s*srgb\s+${num}(%?)\s+${num}(%?)\s+${num}(%?)\s*(?:/\s*${num}%?\s*)?\)$`, "i");

const byte = (v: number) => Math.min(255, Math.max(0, v));

/** The color in `text` as red, green and blue from 0 to 255, or null when it is not one this reads:
 * `#rgb`, `#rrggbb`, `rgb()` and `rgba()` (with commas or spaces), and `color(srgb r g b)`. An
 * alpha is dropped: the mood colors are opaque. */
export function parseColor(text: string): Rgb | null {
  const t = text.trim();
  const hex = /^#([0-9a-f]{3,8})$/i.exec(t);
  if (hex) {
    const h = hex[1];
    if (h.length === 3 || h.length === 4) return [0, 1, 2].map((i) => parseInt(h[i] + h[i], 16)) as Rgb;
    if (h.length === 6 || h.length === 8) return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)) as Rgb;
    return null;
  }
  const f = FUNC.exec(t);
  if (f) return [1, 3, 5].map((i) => byte(f[i + 1] ? (parseFloat(f[i]) * 255) / 100 : parseFloat(f[i]))) as Rgb;
  const s = SRGB.exec(t);
  if (s) return [1, 3, 5].map((i) => byte((s[i + 1] ? parseFloat(s[i]) / 100 : parseFloat(s[i])) * 255)) as Rgb;
  return null;
}

/** What a stage at rest is drawn in: the card's border a tenth of the way toward the text, so the
 * gray reads on the card in both themes. The prototype's grays are `#3a4253` and `#c3c9d6`. */
export function restGray(border: Rgb, dark: boolean): Rgb {
  return mixc(border, dark ? WHITE : [0, 0, 0], 0.1);
}
