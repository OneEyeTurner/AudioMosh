// The room's colors from the song on stage, as pure functions. `palette` finds the two leading vivid
// hues of the cover, `albumTokens` turns them into the accent tokens `app.css` has for each named
// accent, kept inside the same WCAG AA rules `contrastFails` checks them against (`theme.test.ts`
// proves it over a grid of hues, saturations and lightnesses). `album.svelte.ts` reads the cover and
// `App.svelte` writes the tokens to the root.

import { contrast, rgb, type RGB } from "./appearance.ts";

export interface Palette {
  /** The cover's leading vivid color. The accent takes its hue. */
  primary: RGB;
  /** The next vivid hue, at least 90 degrees away, or the primary turned 40 degrees. */
  secondary: RGB;
}

const BINS = 12;
/** The least chroma, on average over every pixel, that a cover needs to lend a palette. */
const MIN_COLOR = 0.12;
/** A second hue must carry at least this share of the first one's weight, or it is made up. */
const MIN_SECOND = 0.2;

function toHsl([r, g, b]: RGB): [number, number, number] {
  const [R, G, B] = [r / 255, g / 255, b / 255];
  const max = Math.max(R, G, B);
  const min = Math.min(R, G, B);
  const l = (max + min) / 2;
  const d = max - min;
  if (d === 0) return [0, 0, l];
  const s = d / (1 - Math.abs(2 * l - 1));
  const h = max === R ? ((G - B) / d + 6) % 6 : max === G ? (B - R) / d + 2 : (R - G) / d + 4;
  return [h * 60, s, l];
}

/** An sRGB color from hue in degrees, saturation and lightness from 0 to 1. */
export function fromHsl(h: number, s: number, l: number): RGB {
  const c = (1 - Math.abs(2 * l - 1)) * s;
  const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
  const m = l - c / 2;
  const [r, g, b] = h < 60 ? [c, x, 0] : h < 120 ? [x, c, 0] : h < 180 ? [0, c, x] : h < 240 ? [0, x, c] : h < 300 ? [x, 0, c] : [c, 0, x];
  return [r, g, b].map((v) => Math.round((v + m) * 255)) as RGB;
}

const hex = (c: RGB) => "#" + c.map((v) => v.toString(16).padStart(2, "0")).join("");
const rgba = ([r, g, b]: RGB, a: number) => `rgba(${r}, ${g}, ${b}, ${a})`;

/** The two leading hues of art given as RGBA bytes, or null when it is too gray or too dark to lend
 * any. Each pixel weighs by its chroma into one of 12 hue bins of 30 degrees. The heaviest bin and
 * its two neighbors give the primary, the average of their pixels. The secondary is the heaviest
 * bin at least 90 degrees away with a fifth of that weight, and otherwise the primary turned 40
 * degrees, so a one-color cover still has two. */
export function palette(rgba: ArrayLike<number>): Palette | null {
  const weight = new Array<number>(BINS).fill(0);
  const sum = Array.from({ length: BINS }, () => [0, 0, 0]);
  const pixels = Math.floor(rgba.length / 4);
  let total = 0;
  for (let p = 0; p < pixels; p++) {
    const [r, g, b, a] = [rgba[4 * p], rgba[4 * p + 1], rgba[4 * p + 2], rgba[4 * p + 3]];
    const max = Math.max(r, g, b);
    const chroma = (max - Math.min(r, g, b)) / 255;
    if (chroma === 0 || a < 128) continue;
    const [h] = toHsl([r, g, b]);
    const bin = Math.floor(h / 30) % BINS;
    weight[bin] += chroma;
    sum[bin][0] += chroma * r;
    sum[bin][1] += chroma * g;
    sum[bin][2] += chroma * b;
    total += chroma;
  }
  if (pixels === 0 || total / pixels < MIN_COLOR) return null;
  // A hue near a bin's edge spreads over two bins, so each bin counts half its neighbors.
  const at = (i: number) => (i + BINS) % BINS;
  const near = (i: number) => weight[at(i - 1)] / 2 + weight[i] + weight[at(i + 1)] / 2;
  const mean = (i: number): RGB => {
    const w = weight[at(i - 1)] + weight[i] + weight[at(i + 1)];
    return [0, 1, 2].map((k) => Math.round((sum[at(i - 1)][k] + sum[i][k] + sum[at(i + 1)][k]) / w)) as RGB;
  };
  let first = 0;
  for (let i = 1; i < BINS; i++) if (near(i) > near(first)) first = i;
  let second = -1;
  for (let i = 0; i < BINS; i++) {
    const gap = Math.min(at(i - first), at(first - i));
    if (gap >= 3 && near(i) >= MIN_SECOND * near(first) && (second < 0 || near(i) > near(second))) second = i;
  }
  const primary = mean(first);
  if (second >= 0) return { primary, secondary: mean(second) };
  const [h, s, l] = toHsl(primary);
  return { primary, secondary: fromHsl((h + 40) % 360, s, l) };
}

/** `palette` of whatever `read` returns, or null when `read` throws: a canvas that holds a cover
 * from another origin refuses `getImageData`, and a cover must never break the page. */
export function paletteOf(read: () => ArrayLike<number>): Palette | null {
  try {
    return palette(read());
  } catch {
    return null;
  }
}

/** What `app.css` gives each theme to sit on: `--bg`, `--surface` and `--surface-2`. `theme.test.ts`
 * checks they match it. */
export const GROUNDS = {
  dark: { bg: "#0b0d12", surface: "#12151c", surface2: "#181c25" },
  light: { bg: "#f4f5f9", surface: "#ffffff", surface2: "#eef0f6" },
} as const;

/** Steps the lightness from `from` by `step` until `ok` holds for the color, hue and saturation kept.
 * The ends of the range always pass the rules `albumTokens` uses, so the search ends. */
function settle(h: number, s: number, from: number, step: number, ok: (c: RGB) => boolean): RGB {
  let l = from;
  while (l > 0.02 && l < 0.98 && !ok(fromHsl(h, s, l))) l += step;
  return fromHsl(h, s, l);
}

/** The accent tokens for a palette in a theme, plus `--mood-1` and `--mood-2`, which the haze, the
 * glow and the bars take. The hue is the cover's. The saturation is held in a vivid range and the
 * lightness moved, a step at a time, until each token meets the rule `contrastFails` sets it:
 * `--accent` 3:1 on the card, white text on the strong and deep accents 4.5:1, the accent text 4.5:1
 * and the focus ring 3:1 on every ground, the soft gradient's two stops included. */
export function albumTokens(p: Palette, theme: "dark" | "light"): Record<`--${string}`, string> {
  const dark = theme === "dark";
  const g = GROUNDS[theme];
  const [h, s0] = toHsl(p.primary);
  const s = Math.min(0.9, Math.max(0.55, s0));
  const [h2, s2] = toHsl(p.secondary);
  const sec = Math.min(0.9, Math.max(0.55, s2));
  const surface = rgb(g.surface);
  const white: RGB = [255, 255, 255];
  const onSurface = (c: RGB) => contrast(c, surface) >= 3;
  const underWhite = (c: RGB) => contrast(white, c) >= 4.5;

  const accent = settle(h, s, dark ? 0.62 : 0.5, dark ? 0.01 : -0.01, onSurface);
  const strong = settle(h, s, dark ? 0.52 : 0.42, -0.01, underWhite);
  const deep = settle(h, s, dark ? 0.44 : 0.36, -0.01, underWhite);
  // The two stops of the soft gradient over a card. Their color is the strong accent's and the
  // second hue's, a shade down from the mood colors, so a bright cover cannot lift the card's
  // ground under the muted text.
  const mood2 = fromHsl(h2, sec, dark ? 0.6 : 0.46);
  const stops: [RGB, number][] = dark
    ? [[strong, 0.18], [fromHsl(h2, sec, 0.45), 0.12]]
    : [[strong, 0.1], [fromHsl(h2, sec, 0.38), 0.08]];
  const soft = stops.map(([c, a]) => rgb(rgba(c, a), surface));
  const grounds = [rgb(g.bg), surface, rgb(g.surface2), ...soft];
  const readable = (min: number) => (c: RGB) => grounds.every((bg) => contrast(c, bg) >= min);
  const text = settle(h, s, dark ? 0.72 : 0.38, dark ? 0.01 : -0.01, readable(4.5));
  const focus = settle(h, s, dark ? 0.72 : 0.38, dark ? 0.01 : -0.01, readable(3));
  const mood1 = accent;

  return {
    "--accent": hex(accent),
    "--accent-strong": hex(strong),
    "--accent-deep": hex(deep),
    "--accent-text": hex(text),
    "--focus": hex(focus),
    "--live": `linear-gradient(135deg, ${hex(accent)}, ${hex(mood2)})`,
    "--live-soft": `linear-gradient(135deg, ${stops.map(([c, a]) => rgba(c, a)).join(", ")})`,
    "--glow": rgba(accent, 0.16),
    "--mood-1": hex(mood1),
    "--mood-2": hex(mood2),
  };
}
