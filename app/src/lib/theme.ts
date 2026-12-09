// The room's look from the song on stage, as pure functions. `artOf` reads what a cover lends once:
// four swatches (k-means on its pixels) and the two leading vivid hues. `look` turns that into a
// ground (a base color under four soft fields, which `Backdrop.svelte` paints) and the color tokens
// that sit on it. Every ground color is tone-mapped into a luminance band, so the text can keep its
// contrast on any cover; `theme.test.ts` proves it over generated covers. `album.svelte.ts` reads
// the cover and `App.svelte` writes the tokens to the root.

import { contrast, luminance, type RGB } from "./appearance.ts";

export type Shade = "dark" | "light";

export interface Palette {
  /** The cover's leading vivid color. The accent takes its hue. */
  primary: RGB;
  /** The next vivid hue, at least 90 degrees away, or the primary turned 40 degrees. */
  secondary: RGB;
}

/** One cluster of the cover's pixels, with where they sit (0 to 1 from the top left). */
export interface Swatch {
  color: RGB;
  weight: number;
  x: number;
  y: number;
}

/** What a cover lends, before any theme: read once per cover, so a theme switch reads nothing again. */
export interface Art {
  /** Up to four clusters, heaviest first. */
  swatches: Swatch[];
  /** The two leading vivid hues, or null for a gray or dark cover. The accent's hue. */
  palette: Palette | null;
}

/** One soft field of the backdrop, already in the theme's band. `x` and `y` are its anchor, 0 to 1. */
export interface Field {
  color: RGB;
  x: number;
  y: number;
  size: number;
  alpha: number;
}

/** What the backdrop paints: a base color under four fields, in one theme's band. */
export interface Ground {
  theme: Shade;
  base: RGB;
  fields: [Field, Field, Field, Field];
}

export type TokenSet = Record<`--${string}`, string>;

export interface Look {
  ground: Ground;
  /** Every color token the root takes. A named accent's own tokens stay with `app.css`. */
  tokens: TokenSet;
}
/** The darkest and lightest color the room can show under text, over the ground and the solid
 * sheets with the layers of one stack. */
interface Corners {
  lo: RGB;
  hi: RGB;
}

/** The white layers the room draws over the ground, as alphas, as `app.css` writes them (`--row`,
 * `--field`, `--control-hover`, and the grain tile `Backdrop.svelte` lays down). The dark theme's
 * field is black, so it adds no white. `theme.test.ts` checks that `app.css` uses the same alphas.
 * A row holds at most one layer, a field, a control, a hovered control or a pressed one, and never
 * another row (`--live-soft` marks a row in place of `--row`), so a hovered control on a row is the
 * deepest stack, and a pressed one, whose fill is no deeper than a row, shows its accent icon on
 * two rows' worth. Muted text and the status colors sit at most on a field on a row, never on a
 * control's fill: a danger button and a chip have none, and a hovered danger button turns solid. */
export const GRAIN = 0.025;
export const LAYERS = {
  dark: { row: 0.07, field: 0, controlHover: 0.14 },
  light: { row: 0.42, field: 0.42, controlHover: 0.75 },
} as const;

/** The HSL lightness muted text and the status colors keep to. Past it red turns pink and then
 * white, amber turns cream, and muted text turns as light (dark theme) or as dark (light theme) as
 * the text. When one cannot find its contrast inside it, `look` narrows the ground. */
export const KEPT_LIGHTNESS = [0.2, 0.8] as const;

/** `--amber-bg` as `app.css` writes it: the wash behind amber text. The amber text is settled over
 * it, so it needs these numbers; `theme.test.ts` checks `app.css` has the same. */
export const AMBER_WASH = {
  dark: { color: [245, 158, 11], alpha: 0.12 },
  light: { color: [217, 119, 6], alpha: 0.1 },
} as const;

/** The ground's luminance band for each theme. A cover's own accent is settled against its ground,
 * so a cover gets the wide band. The default ground carries the named accents, whose colors are
 * fixed in `app.css`, so it stays darker (dark) or paler (light), where every one of them keeps
 * its contrast; `theme.test.ts` fails when an accent in `app.css` would not. */
const BANDS = {
  cover: { dark: [0.006, 0.06], light: [0.62, 0.86] },
  default: { dark: [0.006, 0.01], light: [0.8, 0.88] },
} as const;
/** The most chroma (OKLCH) a ground color keeps: rich, never loud. */
const CHROMA_CAP = { dark: 0.11, light: 0.05 };
/** How much white `--surface` and `--surface-2` lay over the ground's base. */
const SHEETS = { dark: [0.05, 0.08], light: [0.55, 0.35] } as const;
/** The default ground's colors as hue, saturation, lightness: dim violet and teal on navy. */
const DEFAULT_GROUND: [number, number, number][] = [[262, 0.35, 0.3], [230, 0.3, 0.18], [190, 0.35, 0.22], [300, 0.3, 0.25]];
/** Where each field floats, before it drifts. */
const ANCHORS = [[0.18, 0.2], [0.84, 0.24], [0.22, 0.86], [0.8, 0.82]] as const;

const BINS = 12;
/** The least chroma, on average over every pixel, that a cover needs to lend a palette. */
const MIN_COLOR = 0.12;
/** A second hue must carry at least this share of the first one's weight, or it is made up. */
const MIN_SECOND = 0.2;
const KMEANS_STEPS = 10;

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const hex = (c: RGB) => "#" + c.map((v) => Math.round(v).toString(16).padStart(2, "0")).join("");
const mix = (a: RGB, b: RGB, t: number): RGB => a.map((v, i) => Math.round(v * (1 - t) + b[i] * t)) as RGB;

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
  h = ((h % 360) + 360) % 360;
  const c = (1 - Math.abs(2 * l - 1)) * s;
  const x = c * (1 - Math.abs(((h / 60) % 2) - 1));
  const m = l - c / 2;
  const [r, g, b] = h < 60 ? [c, x, 0] : h < 120 ? [x, c, 0] : h < 180 ? [0, c, x] : h < 240 ? [0, x, c] : h < 300 ? [x, 0, c] : [c, 0, x];
  return [r, g, b].map((v) => Math.round((v + m) * 255)) as RGB;
}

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

/** Up to four clusters of the opaque pixels, by k-means in RGB, started from four lightness
 * quantiles so the same cover always gives the same swatches. A cluster that ends empty is dropped. */
function swatchesOf(rgba: ArrayLike<number>): Swatch[] {
  const side = Math.max(1, Math.round(Math.sqrt(Math.floor(rgba.length / 4))));
  const span = Math.max(1, side - 1);
  const pts: { c: RGB; x: number; y: number }[] = [];
  for (let i = 0; 4 * i + 3 < rgba.length; i++) {
    if (rgba[4 * i + 3] < 128) continue;
    pts.push({ c: [rgba[4 * i], rgba[4 * i + 1], rgba[4 * i + 2]], x: (i % side) / span, y: Math.floor(i / side) / span });
  }
  if (!pts.length) return [];
  const byLight = [...pts].sort((a, b) => luminance(a.c) - luminance(b.c));
  let centers = [0.12, 0.4, 0.65, 0.9].map((q) => [...byLight[Math.floor(q * (byLight.length - 1))].c]);
  let groups: { n: number; c: number[]; x: number; y: number }[] = [];
  for (let step = 0; step < KMEANS_STEPS; step++) {
    groups = centers.map(() => ({ n: 0, c: [0, 0, 0], x: 0, y: 0 }));
    for (const p of pts) {
      let best = 0;
      let bestDist = Infinity;
      centers.forEach((c, k) => {
        const d = (c[0] - p.c[0]) ** 2 + (c[1] - p.c[1]) ** 2 + (c[2] - p.c[2]) ** 2;
        if (d < bestDist) [bestDist, best] = [d, k];
      });
      const g = groups[best];
      g.n++;
      g.x += p.x;
      g.y += p.y;
      p.c.forEach((v, i) => (g.c[i] += v));
    }
    centers = groups.map((g, k) => (g.n ? g.c.map((v) => v / g.n) : centers[k]));
  }
  const swatches: (Swatch & { n: number })[] = [];
  groups.forEach((g, k) => {
    if (g.n) swatches.push({ color: centers[k].map(Math.round) as RGB, weight: g.n / pts.length, x: g.x / g.n, y: g.y / g.n, n: g.n });
  });
  return swatches.sort((a, b) => b.weight - a.weight).map(({ n: _n, ...s }) => s);
}

/** What the cover's RGBA bytes lend, or null when no pixel is opaque. */
export function artOf(rgba: ArrayLike<number>): Art | null {
  const swatches = swatchesOf(rgba);
  return swatches.length ? { swatches, palette: palette(rgba) } : null;
}

/** `artOf` of whatever `read` returns, or null when `read` throws: a canvas that holds a cover
 * from another origin refuses `getImageData`, and a cover must never break the page. */
export function artFrom(read: () => ArrayLike<number>): Art | null {
  try {
    return artOf(read());
  } catch {
    return null;
  }
}

// OKLCH, to move a color's lightness without moving its hue.
const toLin = (v: number) => { const s = v / 255; return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; };
const fromLin = (v: number) => 255 * (v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055);

function toOklch(c: RGB): [number, number, number] {
  const [r, g, b] = c.map(toLin);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  return [L, Math.hypot(A, B), Math.atan2(B, A)];
}

/** An sRGB color from OKLCH, or null outside the gamut. */
function fromOklch(L: number, C: number, h: number): RGB | null {
  const A = C * Math.cos(h);
  const B = C * Math.sin(h);
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
  const lin = [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s, -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s, -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s];
  if (lin.some((v) => v < -1e-4 || v > 1.0001)) return null;
  return lin.map((v) => Math.round(fromLin(clamp(v, 0, 1)))) as RGB;
}

/** Darkened yellows read as olive, so in the dark band they lean toward amber. Radians in and out. */
function warm(hRad: number, dark: boolean): number {
  let h = ((hRad * 180) / Math.PI + 360) % 360;
  if (dark && h > 50 && h < 130) h = h < 100 ? 50 + (h - 50) * 0.44 : 72 + (h - 100) * (58 / 30);
  return (h * Math.PI) / 180;
}

/** The color with the hue of `c`, its chroma capped and cut to fit sRGB, and luminance `y`. */
function toneTo(c: RGB, y: number, cap: number, dark: boolean): RGB {
  const [, C0, h0] = toOklch(c);
  const h = warm(h0, dark);
  const at = (L: number): RGB => {
    let C = Math.min(C0, cap);
    let out = fromOklch(L, C, h);
    while (!out && C > 0.001) {
      C *= 0.9;
      out = fromOklch(L, C, h);
    }
    return out ?? fromOklch(L, 0, h)!;
  };
  let lo = 0;
  let hi = 1;
  for (let i = 0; i < 24; i++) {
    const m = (lo + hi) / 2;
    if (luminance(at(m)) < y) lo = m;
    else hi = m;
  }
  return at((lo + hi) / 2);
}

/** Each color into the band. Half its place comes from its own lightness, half from its rank among
 * the set, so a cover of near browns still spreads from dark to light. `squeeze` narrows the band
 * from its far end: the dark band's top comes down, the light band's bottom goes up. `chroma` scales
 * the chroma cap, down to none: a closed band of no chroma is one plain gray, which any text color
 * reads on. */
function toBand(cs: RGB[], theme: Shade, band: readonly [number, number], squeeze: number, chroma: number): RGB[] {
  const dark = theme === "dark";
  const [a, b] = dark ? [band[0], Math.max(band[0], band[1] - squeeze)] : [Math.min(band[1], band[0] + squeeze), band[1]];
  const cap = CHROMA_CAP[theme] * chroma;
  const r = cs.map((c) => Math.sqrt(luminance(c)));
  const lo = Math.min(...r);
  const hi = Math.max(...r);
  return cs.map((c, i) => toneTo(c, a + (b - a) * (0.5 * r[i] + 0.5 * (hi - lo > 0.02 ? (r[i] - lo) / (hi - lo) : r[i])), cap, dark));
}

/** The ground a cover (or none) gives in a theme: the heaviest swatch is the base, and each swatch
 * floats on the anchor nearest where its pixels sit, as large as its share. A cover with fewer than
 * four swatches repeats its heaviest. */
function groundOf(art: Art | null, theme: Shade, band: readonly [number, number], squeeze: number, chroma: number): Ground {
  if (!art) {
    const tones = toBand(DEFAULT_GROUND.map(([h, s, l]) => fromHsl(h, s, l)), theme, band, squeeze, chroma);
    const fields = ANCHORS.map(([x, y], i) => ({ color: tones[i], x, y, size: 1, alpha: 0.8 })) as Ground["fields"];
    const sorted = [...tones].sort((a, b) => luminance(a) - luminance(b));
    return { theme, base: theme === "dark" ? sorted[0] : sorted[sorted.length - 1], fields };
  }
  const tones = toBand(art.swatches.map((s) => s.color), theme, band, squeeze, chroma);
  const left = art.swatches.map((s, i) => ({ ...s, color: tones[i] }));
  const heaviest = left[0];
  const fields = ANCHORS.map(([x, y]) => {
    let best = -1;
    let bestDist = Infinity;
    left.forEach((s, i) => {
      const d = (s.x - x) ** 2 + (s.y - y) ** 2;
      if (d < bestDist) [bestDist, best] = [d, i];
    });
    const s = best < 0 ? heaviest : left.splice(best, 1)[0];
    return { color: s.color, x, y, size: 0.5 + Math.sqrt(s.weight), alpha: Math.min(1, 0.45 + 1.4 * s.weight) };
  }) as Ground["fields"];
  return { theme, base: heaviest.color, fields };
}

/** The darkest and lightest color the room can show under text, with `over` the white layers drawn
 * on the ground. Every blend of the ground's colors and the layers stays channel by channel between
 * the channel-wise darkest and lightest color, so a text color with the ratio against both corners
 * has it everywhere. */
function cornersOf(colors: RGB[], over: number[]): Corners {
  const lo: RGB = [255, 255, 255];
  const hi: RGB = [0, 0, 0];
  for (const c of colors) for (let i = 0; i < 3; i++) [lo[i], hi[i]] = [Math.min(lo[i], c[i]), Math.max(hi[i], c[i])];
  const combine = (alphas: number[]) => 1 - alphas.reduce((p, a) => p * (1 - a), 1);
  return {
    lo: mix(lo, [0, 0, 0], combine([GRAIN])),
    hi: mix(hi, [255, 255, 255], combine([...over, GRAIN])),
  };
}

/** The darkest and lightest the room can paint under a row, over every ground `look` can give in
 * `theme`: every hue at the chroma cap, at both far ends of both bands, with the solid sheets, a
 * row's white and the grain, as `cornersOf` takes them. A mark with its contrast against both holds
 * it on any cover and on none. A member's name tag settles its color against these (`legibility.ts`). */
function roomCornersOf(theme: Shade): { lo: string; hi: string } {
  const dark = theme === "dark";
  const white: RGB = [255, 255, 255];
  const ends = [Math.min(BANDS.cover[theme][0], BANDS.default[theme][0]), Math.max(BANDS.cover[theme][1], BANDS.default[theme][1])];
  const colors: RGB[] = [];
  for (let h = 0; h < 360; h += 5) {
    for (const y of ends) {
      const c = toneTo(fromHsl(h, 1, 0.5), y, CHROMA_CAP[theme], dark);
      colors.push(c, ...SHEETS[theme].map((a) => mix(c, white, a)));
    }
  }
  const { lo, hi } = cornersOf(colors, [LAYERS[theme].row]);
  return { lo: hex(lo), hi: hex(hi) };
}

export const ROOM_CORNERS = { dark: roomCornersOf("dark"), light: roomCornersOf("light") } as const;

/** Steps the lightness from `from` by `step` until `ok` holds for the color, hue and saturation kept.
 * The far ends of the range are near black and near white, which pass every rule `look` uses once
 * the ground sits in its band, so the search ends. */
function settleLightness(h: number, s: number, from: number, step: number, ok: (c: RGB) => boolean): RGB {
  let l = from;
  while (l > 0.02 && l < 0.98 && !ok(fromHsl(h, s, l))) l += step;
  return fromHsl(h, s, l);
}

/** The look for a theme. `art` null (no cover, a cover that fails to read, or Album art off) gives
 * the default ground and no accent tokens, so `app.css`'s `[data-accent]` rule applies. A cover
 * also gives the accent tokens, from its leading hue (violet's 262 degrees when it has no vivid
 * one). */
export function look(art: Art | null, theme: Shade): Look {
  const band = BANDS[art ? "cover" : "default"][theme];
  // The ground is as light (dark theme) or as dark (light theme) as it can be while every token
  // keeps its contrast, the text its 7:1, and muted text and the status colors their hue. The band
  // narrows a step at a time until they do. A closed band can still fail when the hull of its
  // colors is tinted, so then the chroma goes too, which ends in plain gray.
  const step = theme === "dark" ? 0.003 : 0.01;
  const closes = Math.ceil((band[1] - band[0]) / step);
  for (let n = 0; ; n++) {
    const squeeze = Math.min(band[1] - band[0], n * step);
    const chroma = Math.max(0, 1 - Math.max(0, n - closes) / 10);
    const ground = groundOf(art, theme, band, squeeze, chroma);
    const built = tokensOf(ground, art, theme);
    if (built.fits || chroma === 0) return { ground, tokens: built.tokens };
  }
}

function tokensOf(ground: Ground, art: Art | null, theme: Shade) {
  const dark = theme === "dark";
  const base = ground.base;
  const white: RGB = [255, 255, 255];
  const [surface, surface2] = SHEETS[theme].map((a) => mix(base, white, a));
  const colors = [base, ...ground.fields.map((f) => f.color), surface, surface2];
  // Text, the accent and the focus ring sit on a row (`corners`), where `--text` keeps 7:1. Text
  // also sits on a hovered control on a row (`pressed`), where it keeps AA; at 7:1 there the dark
  // ground could hold only the near black. Muted text and the status colors keep AA on a field on a
  // row (`onField`). Accent text, muted icons and segment labels turn to `--text` on hover.
  const corners = cornersOf(colors, [LAYERS[theme].row]);
  const pressed = cornersOf(colors, [LAYERS[theme].row, LAYERS[theme].controlHover]);
  const onField = cornersOf(colors, [LAYERS[theme].row, LAYERS[theme].field]);
  const kept = (passes: (c: RGB) => boolean) => (c: RGB) => {
    const l = toHsl(c)[2];
    return l >= KEPT_LIGHTNESS[0] && l <= KEPT_LIGHTNESS[1] && passes(c);
  };
  const holds = (on: Corners, min: number) => (c: RGB) => contrast(c, on.hi) >= min && contrast(c, on.lo) >= min;
  const ok = (min: number) => holds(corners, min);
  // Whether every token found its contrast. When one ran out of lightness, `look` maps the ground again.
  let fits = true;
  const settle = (h: number, s: number, from: number, step: number, passes: (c: RGB) => boolean) => {
    const c = settleLightness(h, s, from, step, passes);
    fits &&= passes(c);
    return c;
  };
  const step = dark ? 0.01 : -0.01;
  // The text takes the hue of the cover's leading color, or of the first field, faintly.
  const pal = art?.palette ?? null;
  const [textHue] = toHsl(pal ? pal.primary : ground.fields[0].color);
  const tint = art ? 1 : 0.4;
  const text = settle(textHue, 0.22 * tint, dark ? 0.95 : 0.13, step, (c) => holds(corners, 7)(c) && holds(pressed, 4.5)(c));
  const muted = settle(textHue, 0.14 * tint, dark ? 0.66 : 0.36, step, kept(holds(onField, 4.5)));
  const status = (h: number, s: number, over: (c: RGB) => RGB = (c) => c) =>
    settle(h, s, dark ? 0.66 : 0.32, step, kept((c) => [onField.hi, onField.lo].every((bg) => contrast(c, over(bg)) >= 4.5)));
  const wash = AMBER_WASH[theme];
  const underWash = (bg: RGB) => mix(bg, wash.color as unknown as RGB, wash.alpha);
  const tokens: TokenSet = {
    "--ground-base": hex(base),
    "--ground-1": hex(ground.fields[0].color),
    "--ground-2": hex(ground.fields[1].color),
    "--ground-3": hex(ground.fields[2].color),
    "--ground-4": hex(ground.fields[3].color),
    "--bg": hex(base),
    "--surface": hex(surface),
    "--surface-2": hex(surface2),
    "--border": hex(mix(base, text, 0.16)),
    "--text": hex(text),
    "--muted": hex(muted),
    "--green-text": hex(status(142, 0.65)),
    "--red-text": hex(status(0, 0.85)),
    "--amber-text": hex(status(40, 0.9, underWash)),
  };
  if (art) {
    const [h, s0] = pal ? toHsl(pal.primary) : [262, 0.7];
    const s = clamp(s0, 0.55, 0.9);
    const underWhite = (c: RGB) => contrast(white, c) >= 4.5;
    const accent = settle(h, s, dark ? 0.62 : 0.45, step, ok(3));
    const strong = settle(h, s, dark ? 0.5 : 0.42, -0.01, underWhite);
    const deep = settle(h, s, dark ? 0.42 : 0.36, -0.01, underWhite);
    const [h2] = pal ? toHsl(pal.secondary) : [190];
    const mood2 = fromHsl(h2, 0.7, dark ? 0.62 : 0.45);
    Object.assign(tokens, {
      "--accent": hex(accent),
      "--accent-strong": hex(strong),
      "--accent-deep": hex(deep),
      "--accent-text": hex(settle(h, s, dark ? 0.74 : 0.34, step, ok(4.5))),
      "--focus": hex(settle(h, s, dark ? 0.74 : 0.34, step, ok(3))),
      "--live": `linear-gradient(135deg, ${hex(accent)}, ${hex(mood2)})`,
      "--mood-1": hex(accent),
      "--mood-2": hex(mood2),
    });
  }
  return { tokens, fits };
}
