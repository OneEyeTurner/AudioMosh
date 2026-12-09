// This module has no Svelte or Tauri imports, so `node --test` runs `look.test.ts`.
import { safe, type Avatar } from "./avatar.ts";
import type { SaucerColorSlot } from "./saucer.ts";

/** The outline and the face. Every body color keeps it readable: see `LADDERS`. */
export const INK = "#1e1433";

type Rgb = [number, number, number];
type Oklch = [number, number, number];

const decode8 = (x: number) => (x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4);
const encode8 = (x: number) => (x <= 0.0031308 ? 12.92 * x : 1.055 * x ** (1 / 2.4) - 0.055);
const toLinear = (hex: string): Rgb => [1, 3, 5].map((i) => decode8(parseInt(hex.slice(i, i + 2), 16) / 255)) as Rgb;
const toHex = (rgb: Rgb) => "#" + rgb.map((v) => Math.round(Math.min(1, Math.max(0, encode8(v))) * 255).toString(16).padStart(2, "0")).join("");

function oklchToLinear(L: number, C: number, h: number): Rgb {
  const a = C * Math.cos((h * Math.PI) / 180);
  const b = C * Math.sin((h * Math.PI) / 180);
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s,
  ];
}

function hexToOklch(hex: string): Oklch {
  const [r, g, b] = toLinear(hex);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  return [L, Math.hypot(A, B), ((Math.atan2(B, A) * 180) / Math.PI + 360) % 360];
}

const inGamut = (rgb: Rgb) => rgb.every((v) => v >= -0.0005 && v <= 1.0005);

function oklch(L: number, C: number, h: number): string {
  if (inGamut(oklchToLinear(L, C, h))) return toHex(oklchToLinear(L, C, h));
  let lo = 0;
  let hi = C;
  for (let i = 0; i < 24; i++) {
    const mid = (lo + hi) / 2;
    if (inGamut(oklchToLinear(L, mid, h))) lo = mid;
    else hi = mid;
  }
  return toHex(oklchToLinear(L, lo, h));
}

/** `hex` moved `dL` in OKLab lightness, keeping its hue: for shading. */
export function shade(hex: string, dL: number): string {
  const [L, C, h] = hexToOklch(hex);
  return oklch(Math.min(0.99, Math.max(0.02, L + dL)), C, h);
}

/** WCAG relative luminance of a `#rrggbb` color. */
export function luminance(hex: string): number {
  const [r, g, b] = toLinear(hex);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG contrast ratio between two `#rrggbb` colors, from 1 to 21. */
export function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** Ink or white, whichever reads better on `hex`: for a mark drawn on a swatch. */
export function inkOn(hex: string): string {
  return contrast(INK, hex) >= contrast("#ffffff", hex) ? INK : "#ffffff";
}

function oklabDistance(a: string, b: string): number {
  const [L1, C1, h1] = hexToOklch(a);
  const [L2, C2, h2] = hexToOklch(b);
  const rad = Math.PI / 180;
  return Math.hypot(L1 - L2, C1 * Math.cos(h1 * rad) - C2 * Math.cos(h2 * rad), C1 * Math.sin(h1 * rad) - C2 * Math.sin(h2 * rad));
}

export const HUES: readonly (readonly [degrees: number, name: string])[] = [
  [20, "Red"], [35, "Vermilion"], [50, "Orange"], [65, "Apricot"], [80, "Amber"], [95, "Gold"], [108, "Yellow"], [122, "Chartreuse"],
  [136, "Lime"], [150, "Green"], [164, "Emerald"], [178, "Jade"], [192, "Teal"], [206, "Cyan"], [220, "Sky"], [236, "Azure"],
  [252, "Blue"], [268, "Indigo"], [284, "Violet"], [298, "Purple"], [312, "Orchid"], [326, "Magenta"], [340, "Pink"], [355, "Rose"],
];
export const HUE_COUNT = 24;
export const TONE_COUNT = 8;
export const GREY_FIRST = 192;
export const CLASSIC = 200;

interface Ladder {
  L: readonly number[];
  C: readonly number[];
  words: readonly string[];
  ok(luminance: number, tone: number): boolean;
  step(tone: number): number;
}
export type LadderKey = "body" | "sky";

const LADDERS: Record<LadderKey, Ladder> = {
  body: {
    L: [0.68, 0.725, 0.77, 0.815, 0.86, 0.9, 0.935, 0.965],
    C: [0.2, 0.185, 0.165, 0.145, 0.12, 0.095, 0.07, 0.045],
    words: ["deep", "bold", "bright", "clear", "soft", "light", "pale", "mist"],
    ok: (y) => y >= 0.3,
    step: () => 0.004,
  },
  sky: {
    L: [0.24, 0.3, 0.35, 0.395, 0.8, 0.87, 0.92, 0.96],
    C: [0.075, 0.1, 0.115, 0.12, 0.09, 0.07, 0.05, 0.03],
    words: ["midnight", "night", "dusk", "twilight", "day", "light", "pale", "mist"],
    ok: (y, t) => (t < 4 ? y <= 0.06 : y >= 0.14),
    step: (t) => (t < 4 ? -0.004 : 0.004),
  },
};

const toneCache = new Map<string, string>();

/** The hex of tone `t` (0 to 7) of hue `h` (0 to 23, or -1 for a grey) on `ladder`. */
export function tone(ladder: LadderKey, h: number, t: number): string {
  const key = `${ladder}/${h}/${t}`;
  const known = toneCache.get(key);
  if (known) return known;
  const lad = LADDERS[ladder];
  let L = lad.L[t];
  const C = h < 0 ? 0.012 : lad.C[t];
  const degrees = h < 0 ? 285 : HUES[h][0];
  let hex = oklch(L, C, degrees);
  for (let i = 0; i < 200 && !lad.ok(luminance(hex), t); i++) {
    L += lad.step(t);
    hex = oklch(L, C, degrees);
  }
  toneCache.set(key, hex);
  return hex;
}

export const toneWord = (ladder: LadderKey, t: number) => LADDERS[ladder].words[t];

/** A classic color: a hex, or a word the drawing turns into the part's own color. */
export interface Classic { id: string; name: string; v: string }
const c = (id: string, name: string, v: string): Classic => ({ id, name, v });

export const SHAPE_SLOTS = ["head", "eyes", "look", "mouth", "top", "extra", "pattern", "hat", "glasses", "neck", "sky"] as const;
export const COLOR_SLOTS = ["skin", "backdrop", "eyeColor", "topColor", "patternColor", "hatColor", "glassesColor", "neckColor"] as const;
export type ShapeSlot = (typeof SHAPE_SLOTS)[number];
export type ColorSlot = (typeof COLOR_SLOTS)[number];
/** The 19 slots in byte order. */
export const SLOTS = [...SHAPE_SLOTS, ...COLOR_SLOTS] as const;
export type Slot = ShapeSlot | ColorSlot;

/** What a member wears: a shape option's id for each shape slot, a color byte for each color. */
export type Look = Record<ShapeSlot, string> & Record<ColorSlot, number>;

/** Every part that takes a color, by role. The saucer's six sit under `saucer.`, since its pattern
 * color is not the alien's. Each role names a ladder and its classic list. */
export type ColorRole = ColorSlot | `saucer.${SaucerColorSlot}`;

const ROLES: Record<ColorRole, { ladder: LadderKey; classics: readonly Classic[] }> = {
  skin: {
    ladder: "body",
    classics: [c("lime", "Lime", "#a3e635"), c("mint", "Mint", "#6ee7b7"), c("aqua", "Aqua", "#5eead4"), c("sky", "Sky", "#7dd3fc"), c("periwinkle", "Periwinkle", "#a5b4fc"), c("lilac", "Lilac", "#c4b5fd"), c("orchid", "Orchid", "#e879f9"), c("bubblegum", "Bubblegum", "#f9a8d4"), c("coral", "Coral", "#ff8a65"), c("tangerine", "Tangerine", "#fb923c"), c("lemon", "Lemon", "#fde047"), c("silver", "Silver", "#cbd5e1")],
  },
  backdrop: {
    ladder: "sky",
    classics: [c("night", "Night", "#1e1b4b"), c("nebula", "Nebula", "#4c1d95"), c("deep", "Deep sea", "#0c4a6e"), c("forest", "Forest", "#14532d"), c("plum", "Plum", "#701a75"), c("cream", "Cream", "#fef3c7"), c("dawn", "Dawn", "#fed7aa"), c("rose", "Rose", "#fecdd3"), c("ice", "Ice", "#e0f2fe"), c("sand", "Sand", "#f1e4c3")],
  },
  eyeColor: { ladder: "body", classics: [c("natural", "Natural", "natural")] },
  topColor: { ladder: "body", classics: [c("skin", "Same as skin", "skin")] },
  patternColor: { ladder: "body", classics: [c("shade", "Skin shade", "shade")] },
  hatColor: { ladder: "body", classics: [c("natural", "Natural", "natural")] },
  glassesColor: { ladder: "body", classics: [c("natural", "Natural", "natural")] },
  neckColor: { ladder: "body", classics: [c("natural", "Natural", "natural")] },
  // The saucer's classics are #153's palettes, in its order (`saucer.ts` names them as options).
  "saucer.paint": {
    ladder: "body",
    classics: [c("silver", "Silver", "#cbd5e1"), c("steel", "Steel", "#94a3b8"), c("cobalt", "Cobalt", "#60a5fa"), c("mint", "Mint", "#6ee7b7"), c("lilac", "Lilac", "#c4b5fd"), c("peach", "Peach", "#fdba74"), c("cherry", "Cherry", "#fb7185"), c("gold", "Gold", "#facc15"), c("sea", "Sea", "#2dd4bf"), c("snow", "Snow", "#f1f5f9")],
  },
  "saucer.domeTint": {
    ladder: "body",
    classics: [c("clear", "Clear", "#e0f2fe"), c("mint", "Mint", "#a7f3d0"), c("rose", "Rose", "#fecdd3"), c("amber", "Amber", "#fde68a"), c("violet", "Violet", "#ddd6fe")],
  },
  "saucer.lightColor": {
    ladder: "body",
    classics: [c("lemon", "Lemon", "#fde047"), c("cyan", "Cyan", "#67e8f9"), c("pink", "Pink", "#f9a8d4"), c("lime", "Lime", "#bef264"), c("white", "White", "#ffffff"), c("rainbow", "Rainbow", "rainbow")],
  },
  "saucer.trailColor": { ladder: "body", classics: [c("lights", "Same as lights", "lights")] },
  "saucer.patternColor": { ladder: "body", classics: [c("ink", "Ink", INK)] },
  "saucer.decalColor": { ladder: "body", classics: [c("natural", "Natural", "natural")] },
};

export const classics = (role: ColorRole): readonly Classic[] => ROLES[role].classics;
export const ladderOf = (role: ColorRole): LadderKey => ROLES[role].ladder;
export const hueByte = (hue: number, t: number) => hue * TONE_COUNT + t;

export function validColor(role: ColorRole, b: number): boolean {
  return Number.isInteger(b) && b >= 0 && (b < CLASSIC || b - CLASSIC < ROLES[role].classics.length);
}

/** What a color byte means for a part. A classic's `hex` is null when it is a word. */
export type Color =
  | { kind: "hue"; byte: number; hue: number; tone: number; hex: string; name: string }
  | { kind: "grey"; byte: number; tone: number; hex: string; name: string }
  | { kind: "classic"; byte: number; id: string; word: string; hex: string | null; name: string };

export function color(role: ColorRole, byte: number): Color {
  const { ladder, classics: list } = ROLES[role];
  const b = validColor(role, byte) ? byte : CLASSIC;
  if (b >= CLASSIC) {
    const { id, name, v } = list[b - CLASSIC];
    return { kind: "classic", byte: b, id, word: v, hex: v.startsWith("#") ? v : null, name };
  }
  if (b >= GREY_FIRST) {
    const t = b - GREY_FIRST;
    return { kind: "grey", byte: b, tone: t, hex: tone(ladder, -1, t), name: `Grey, ${LADDERS[ladder].words[t]}` };
  }
  const hue = b >> 3;
  const t = b & 7;
  return { kind: "hue", byte: b, hue, tone: t, hex: tone(ladder, hue, t), name: `${HUES[hue][1]}, ${LADDERS[ladder].words[t]}` };
}

/** The hue and tone on `role`'s ladder nearest to `hex`: where the sliders rest for a classic. */
export function nearestTone(role: ColorRole, hex: string): [hue: number, tone: number] {
  const ladder = ROLES[role].ladder;
  let best: [number, number] = [12, 2];
  let bestDistance = Infinity;
  for (let h = 0; h < HUE_COUNT; h++) {
    for (let t = 0; t < TONE_COUNT; t++) {
      const d = oklabDistance(hex, tone(ladder, h, t));
      if (d < bestDistance) [bestDistance, best] = [d, [h, t]];
    }
  }
  return best;
}

function skinShade(skin: string): string {
  const darker = shade(skin, -0.09);
  return luminance(darker) >= 0.3 ? darker : shade(skin, 0.07);
}

/** The colors an alien draws in, resolved from its bytes. A null is the part's own color, which
 * the drawing knows. */
export interface Palette {
  skin: string;
  backdrop: string;
  top: string | null;
  pattern: string;
  eye: string | null;
  hat: string | null;
  glasses: string;
  neck: string | null;
  /** What a background style draws in: the backdrop a step lighter on a dark one, darker on a light one. */
  sky: string;
}

export function palette(look: Look): Palette {
  const hexOf = (role: ColorSlot) => color(role, look[role]).hex;
  const skin = hexOf("skin") ?? "#a3e635";
  const backdrop = hexOf("backdrop") ?? "#1e1b4b";
  return {
    skin,
    backdrop,
    top: hexOf("topColor"),
    pattern: hexOf("patternColor") ?? skinShade(skin),
    eye: hexOf("eyeColor"),
    hat: hexOf("hatColor"),
    glasses: hexOf("glassesColor") ?? "#f1f5f9",
    neck: hexOf("neckColor"),
    sky: shade(backdrop, hexToOklch(backdrop)[0] < 0.6 ? 0.12 : -0.08),
  };
}

export interface ShapeOption { id: string; label: string; old?: string }
const o = (id: string, label: string, old?: string): ShapeOption => ({ id, label, old });

export const SHAPES: Record<ShapeSlot, readonly ShapeOption[]> = {
  head: [o("round", "Round"), o("egg", "Egg"), o("bean", "Bean"), o("bulb", "Bulb"), o("blob", "Blob"), o("square", "Square"),
    o("pear", "Pear", "egg"), o("heart", "Heart", "round"), o("capsule", "Capsule", "egg"), o("pill", "Pill", "bean"),
    o("gem", "Gem", "square"), o("cloud", "Cloud", "blob"), o("ghost", "Ghost", "bulb"), o("drop", "Drop", "egg")],
  eyes: [o("one", "One"), o("two", "Two"), o("three", "Three"), o("four", "Four"), o("five", "Five", "four"), o("odd", "Big and small", "two")],
  look: [o("dot", "Beady"), o("googly", "Googly"), o("sleepy", "Sleepy"), o("starry", "Starry"), o("spiral", "Dizzy"),
    o("heart", "Hearts", "googly"), o("cat", "Cat", "dot"), o("sparkle", "Sparkly", "googly"), o("happy", "Happy", "sleepy"),
    o("cross", "Knocked out", "spiral"), o("robot", "Robot", "dot"), o("lashes", "Lashes", "googly")],
  mouth: [o("smile", "Smile"), o("grin", "Grin"), o("ooh", "Ooh"), o("fangs", "Fangs"), o("tongue", "Tongue out"), o("zigzag", "Wobbly"),
    o("cat", "Cat", "smile"), o("buck", "Buck teeth", "grin"), o("smirk", "Smirk", "smile"), o("laugh", "Laugh", "grin"),
    o("pout", "Pout", "ooh"), o("tusks", "Tusks", "fangs"), o("whistle", "Whistle", "ooh"), o("beak", "Beak", "ooh")],
  top: [o("bare", "Nothing"), o("antennae", "Two antennae"), o("antenna", "One antenna"), o("pointyEars", "Pointy ears"), o("roundEars", "Round ears"), o("fins", "Fin"),
    o("horns", "Horns", "pointyEars"), o("springs", "Springs", "antennae"), o("sprout", "Sprout", "antenna"), o("stalks", "Eye stalks", "antennae"),
    o("tuft", "Tuft", "antenna"), o("spikes", "Spikes", "fins"), o("bunny", "Long ears", "pointyEars"), o("tentacles", "Tentacles", "antennae")],
  extra: [o("plain", "Nothing"), o("spots", "Spots"), o("freckles", "Freckles"), o("horn", "Horn"), o("blush", "Blush"),
    o("whiskers", "Whiskers", "freckles"), o("nose", "Button nose", "plain"), o("snout", "Snout", "plain"), o("gem", "Gem", "plain"), o("bandage", "Plaster", "plain")],
  pattern: [o("none", "Nothing"), o("stripes", "Stripes"), o("tiger", "Tiger"), o("belly", "Belly"), o("cap", "Two-tone"), o("polka", "Polka dots"), o("stars", "Stars"), o("scales", "Scales")],
  hat: [o("none", "Nothing"), o("beanie", "Beanie"), o("cap", "Cap"), o("topHat", "Top hat"), o("party", "Party hat"), o("crown", "Crown"),
    o("headphones", "Headphones"), o("bow", "Bow"), o("flower", "Flower"), o("halo", "Halo"), o("propeller", "Propeller"), o("wizard", "Wizard hat")],
  glasses: [o("none", "Nothing"), o("round", "Round"), o("shades", "Shades"), o("star", "Star"), o("heart", "Heart"), o("goggles", "Goggles"), o("monocle", "Monocle"), o("visor", "Visor"), o("cinema", "3D")],
  neck: [o("none", "Nothing"), o("scarf", "Scarf"), o("bowtie", "Bow tie"), o("bandana", "Bandana"), o("beads", "Beads"), o("bell", "Bell collar")],
  sky: [o("plain", "Plain"), o("stars", "Stars"), o("rays", "Rays"), o("rings", "Rings"), o("bubbles", "Bubbles")],
};

const optionOf = (slot: ShapeSlot, id: string) => SHAPES[slot].find((x) => x.id === id) ?? SHAPES[slot][0];

/** One maker part: the shape slots and the color it changes together, and the one lock over all of them. */
export type PartKey = "head" | "eyes" | "mouth" | "top" | "extra" | "pattern" | "hat" | "glasses" | "neck" | "sky";

export interface Part<K extends string = PartKey, S extends string = ShapeSlot, C extends string = ColorSlot> {
  key: K;
  label: string;
  /** What the lock says it keeps: "Keep hat when randomizing". */
  noun: string;
  shapes: readonly S[];
  color?: C;
  colorLabel?: string;
  /** Names the shape groups of a part that has more than one. */
  groupLabels?: Partial<Record<S, string>>;
}

export const PARTS: readonly Part[] = [
  { key: "head", label: "Head", noun: "head", shapes: ["head"], color: "skin", colorLabel: "Skin" },
  { key: "eyes", label: "Eyes", noun: "eyes", shapes: ["eyes", "look"], color: "eyeColor", colorLabel: "Eye color", groupLabels: { eyes: "How many", look: "Style" } },
  { key: "mouth", label: "Mouth", noun: "mouth", shapes: ["mouth"] },
  { key: "top", label: "On top", noun: "thing on top", shapes: ["top"], color: "topColor", colorLabel: "Color" },
  { key: "extra", label: "Face", noun: "face marks", shapes: ["extra"] },
  { key: "pattern", label: "Pattern", noun: "pattern", shapes: ["pattern"], color: "patternColor", colorLabel: "Color" },
  { key: "hat", label: "Hat", noun: "hat", shapes: ["hat"], color: "hatColor", colorLabel: "Color" },
  { key: "glasses", label: "Glasses", noun: "glasses", shapes: ["glasses"], color: "glassesColor", colorLabel: "Frame" },
  { key: "neck", label: "Neck", noun: "neck piece", shapes: ["neck"], color: "neckColor", colorLabel: "Color" },
  { key: "sky", label: "Background", noun: "background", shapes: ["sky"], color: "backdrop", colorLabel: "Color" },
];

const OLD_SLOTS = ["head", "eyes", "look", "mouth", "top", "extra", "skin", "backdrop"] as const;

/** A 0.4.0 avatar as a look: the same alien, nothing new worn. Exact. */
export function fromOld(avatar: Avatar): Look {
  const a = safe(avatar);
  const look: Record<string, string | number> = {};
  for (const slot of SHAPE_SLOTS) look[slot] = slot in a ? a[slot as keyof Avatar] : SHAPES[slot][0].id;
  for (const slot of COLOR_SLOTS) look[slot] = CLASSIC + (slot in a ? ROLES[slot].classics.findIndex((x) => x.id === a[slot as keyof Avatar]) : 0);
  return look as Look;
}

/** The index of the classic of `role` that `byte` is, or, for a hue, a tone or a grey, the nearest
 * classic by OKLab distance: for the old skins and backdrops, and for the saucer's #153 colors. A
 * classic that is a word, such as the rainbow, is only ever its own. */
export function nearestClassic(role: ColorRole, byte: number): number {
  const col = color(role, byte);
  if (col.kind === "classic") return col.byte - CLASSIC;
  let best = 0;
  let bestDistance = Infinity;
  ROLES[role].classics.forEach((k, i) => {
    const d = k.v.startsWith("#") ? oklabDistance(col.hex, k.v) : Infinity;
    if (d < bestDistance) [bestDistance, best] = [d, i];
  });
  return best;
}

/** The nearest 0.4.0 alien: what a 0.4.0 friend sees, and what `avatar` in settings keeps. */
export function nearestOld(look: Look): Avatar {
  const avatar: Record<string, string> = {};
  for (const slot of OLD_SLOTS) {
    if (slot === "skin" || slot === "backdrop") {
      avatar[slot] = ROLES[slot].classics[nearestClassic(slot, look[slot])].id;
    } else {
      const op = optionOf(slot, look[slot]);
      avatar[slot] = op.old ?? op.id;
    }
  }
  return safe(avatar);
}

export function encode(look: Look): number[] {
  return SLOTS.map((slot) => (slot in ROLES ? look[slot as ColorSlot] : Math.max(0, SHAPES[slot as ShapeSlot].findIndex((x) => x.id === look[slot as ShapeSlot]))));
}

/** The most bytes a peer or a file may send. */
export const MAX_LOOK_BYTES = 64;

/**
 * Bytes parsed over `avatar`'s own look, as `mosh_core::look::Look::parse` does: null when there
 * are more than 64, else each byte that names an option of its slot replaces the base's, and a
 * missing byte, one that names nothing, or one past slot 18 changes nothing.
 */
export function parse(bytes: unknown, avatar: Avatar): Look | null {
  if (!Array.isArray(bytes) || bytes.length > MAX_LOOK_BYTES) return null;
  const look: Record<string, string | number> = { ...fromOld(avatar) };
  SLOTS.forEach((slot, i) => {
    const b = bytes[i];
    if (slot in ROLES) {
      if (validColor(slot as ColorSlot, b)) look[slot] = b;
    } else if (Number.isInteger(b) && b >= 0 && b < SHAPES[slot as ShapeSlot].length) {
      look[slot] = SHAPES[slot as ShapeSlot][b].id;
    }
  });
  return look as Look;
}

/** A member's look from the bytes they sent and their 0.4.0 avatar: their own nearest old alien when
 * the bytes are refused. */
export const decode = (bytes: unknown, avatar: Avatar): Look => parse(bytes, avatar) ?? fromOld(avatar);

/** The look with `slot` set to option `id`, as its tile shows it: an eye style wears two eyes when
 * the alien has one, and what sits over the face or the top of the head steps aside. */
export function tileLook(look: Look, slot: ShapeSlot, id: string): Look {
  const next = { ...look, [slot]: id };
  if (slot === "look" && next.eyes === "one") next.eyes = "two";
  if (slot === "top" || slot === "extra") next.hat = "none";
  if (slot === "eyes" || slot === "look" || slot === "extra") next.glasses = "none";
  return next;
}

const NOTHING_ODDS: Partial<Record<ShapeSlot, number>> = { pattern: 0.5, hat: 0.45, glasses: 0.6, neck: 0.6, sky: 0.5, extra: 0.4 };

/** What a member wears on one side, the alien or the saucer, as the maker and Randomize read it. */
export interface Side<K extends string, S extends string, C extends string> {
  parts: readonly Part<K, S, C>[];
  shapes: Record<S, readonly ShapeOption[]>;
  /** The color role a color slot draws from. */
  role(slot: C): ColorRole;
  /** The shapes Randomize leaves on their first option, and the share of draws that does. */
  nothing: Partial<Record<S, number>>;
}
export type Worn<S extends string, C extends string> = Record<S, string> & Record<C, number>;

export const ALIEN_SIDE: Side<PartKey, ShapeSlot, ColorSlot> = { parts: PARTS, shapes: SHAPES, role: (slot) => slot, nothing: NOTHING_ODDS };

export const pickIndex = (n: number, rand: () => number) => Math.min(n - 1, Math.floor(rand() * n));

function pickColor(role: ColorRole, rand: () => number): number {
  const n = ROLES[role].classics.length;
  const x = rand();
  if (x < (n > 1 ? 0.35 : 0.3)) return CLASSIC + pickIndex(n, rand);
  if (x < 0.4) return GREY_FIRST + pickIndex(TONE_COUNT, rand);
  return hueByte(pickIndex(HUE_COUNT, rand), pickIndex(TONE_COUNT, rand));
}

/**
 * A new random look of `side`, never the one given, that keeps every locked part. `rand` returns a
 * number in [0, 1), like `Math.random`. With every part locked there is nothing to change, and the
 * look comes back as it was.
 */
export function randomizeSide<K extends string, S extends string, C extends string>(
  side: Side<K, S, C>,
  look: Worn<S, C>,
  lockedParts: ReadonlySet<string>,
  rand: () => number,
): Worn<S, C> {
  const free = side.parts.filter((p) => !lockedParts.has(p.key));
  if (free.length === 0) return look;
  const slots = side.parts.flatMap((p) => [...p.shapes, ...(p.color ? [p.color] : [])]);
  const same = (a: Record<string, string | number>) => slots.every((slot) => a[slot] === look[slot]);
  const pickShape = (slot: S) => {
    const list = side.shapes[slot];
    const odds = side.nothing[slot];
    return odds !== undefined && rand() < odds ? list[0].id : list[pickIndex(list.length, rand)].id;
  };
  let next: Record<string, string | number> = look;
  for (let tries = 0; tries < 10 && same(next); tries++) {
    next = { ...look };
    for (const part of free) {
      for (const slot of part.shapes) next[slot] = pickShape(slot);
      if (part.color) next[part.color] = pickColor(side.role(part.color), rand);
    }
  }
  if (same(next)) {
    const slot = free[0].shapes[0];
    const list = side.shapes[slot];
    next = { ...look, [slot]: list[(list.findIndex((x) => x.id === look[slot]) + 1) % list.length].id };
  }
  return next as Worn<S, C>;
}

export const randomize = (look: Look, lockedParts: ReadonlySet<string>, rand: () => number): Look => randomizeSide(ALIEN_SIDE, look, lockedParts, rand);

/** The alien in words: "Lime alien, round head, two googly eyes, smile, two antennae, night background". */
export function describe(look: Look): string {
  const say = (slot: ShapeSlot) => optionOf(slot, look[slot]).label.toLowerCase();
  const eyes = `${say("eyes")} ${say("look")} ${look.eyes === "one" ? "eye" : "eyes"}`;
  const parts = [`${color("skin", look.skin).name} alien`, `${say("head")} head`, eyes, say("mouth")];
  if (look.top !== "bare") parts.push(say("top"));
  if (look.extra !== "plain") parts.push(say("extra"));
  for (const slot of ["pattern", "hat", "glasses", "neck"] as const) if (look[slot] !== "none") parts.push(say(slot));
  parts.push(`${color("backdrop", look.backdrop).name.toLowerCase()} background`);
  return parts.join(", ");
}

export const GONE_COLOR = "#8b93a7";

/** The color a member's slots and tiles take from their alien's skin, as their look draws it. A
 * member who left, or who is not in the view, is grey. */
export function memberColor(
  view: { members: { idx: number; avatar: unknown; look: unknown }[] } | null | undefined,
  member: number | null,
): string {
  const m = member === null ? undefined : view?.members.find((m) => m.idx === member);
  return m ? palette(decode(m.look, safe(m.avatar))).skin : GONE_COLOR;
}
