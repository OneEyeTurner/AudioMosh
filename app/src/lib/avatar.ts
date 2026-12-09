// A member's alien: eight named choices, as `mosh_core::avatar::Avatar` serializes them. The room
// sends only these choices, never an image, and the app draws the alien from them. This module
// has no Svelte or Tauri imports, so `node --test` runs `avatar.test.ts`.

/** Every option of each feature, in the order `mosh-core` numbers them on the wire. */
export const OPTIONS = {
  head: ["round", "egg", "bean", "bulb", "blob", "square"],
  eyes: ["one", "two", "three", "four"],
  look: ["dot", "googly", "sleepy", "starry", "spiral"],
  mouth: ["smile", "grin", "ooh", "fangs", "tongue", "zigzag"],
  top: ["bare", "antennae", "antenna", "pointyEars", "roundEars", "fins"],
  extra: ["plain", "spots", "freckles", "horn", "blush"],
  skin: ["lime", "mint", "aqua", "sky", "periwinkle", "lilac", "orchid", "bubblegum", "coral", "tangerine", "lemon", "silver"],
  backdrop: ["night", "nebula", "deep", "forest", "plum", "cream", "dawn", "rose", "ice", "sand"],
} as const;

export type Feature = keyof typeof OPTIONS;
export type Avatar = { [F in Feature]: (typeof OPTIONS)[F][number] };

/** `Avatar::default()`: the alien of a member that chose none, such as the `mosh` CLI. */
export const DEFAULT_AVATAR: Avatar = {
  head: "round",
  eyes: "two",
  look: "googly",
  mouth: "smile",
  top: "antennae",
  extra: "plain",
  skin: "lime",
  backdrop: "night",
};

/** What the alien is doing: `idle` blinks now and then, `cheer` hops, `dance` sways. */
export type Mood = "idle" | "cheer" | "dance";
export const MOODS: readonly Mood[] = ["idle", "cheer", "dance"];

/** The outline and the face. Every skin keeps it readable: see `contrast` and the palette test. */
export const INK = "#1e1433";

export const SKIN_RGB: Record<Avatar["skin"], string> = {
  lime: "#a3e635",
  mint: "#6ee7b7",
  aqua: "#5eead4",
  sky: "#7dd3fc",
  periwinkle: "#a5b4fc",
  lilac: "#c4b5fd",
  orchid: "#e879f9",
  bubblegum: "#f9a8d4",
  coral: "#ff8a65",
  tangerine: "#fb923c",
  lemon: "#fde047",
  silver: "#cbd5e1",
};

export const BACKDROP_RGB: Record<Avatar["backdrop"], string> = {
  night: "#1e1b4b",
  nebula: "#4c1d95",
  deep: "#0c4a6e",
  forest: "#14532d",
  plum: "#701a75",
  cream: "#fef3c7",
  dawn: "#fed7aa",
  rose: "#fecdd3",
  ice: "#e0f2fe",
  sand: "#f1e4c3",
};

/** Each feature's name in the maker. */
export const FEATURE_LABEL: Record<Feature, string> = {
  head: "Head",
  eyes: "Eyes",
  look: "Eye style",
  mouth: "Mouth",
  top: "On top",
  extra: "Extra",
  skin: "Skin",
  backdrop: "Background",
};

/** Each option's name, as the maker shows it and a screen reader says it. */
export const LABELS: { [F in Feature]: Record<Avatar[F], string> } = {
  head: { round: "Round", egg: "Egg", bean: "Bean", bulb: "Bulb", blob: "Blob", square: "Square" },
  eyes: { one: "One", two: "Two", three: "Three", four: "Four" },
  look: { dot: "Beady", googly: "Googly", sleepy: "Sleepy", starry: "Starry", spiral: "Dizzy" },
  mouth: { smile: "Smile", grin: "Grin", ooh: "Ooh", fangs: "Fangs", tongue: "Tongue out", zigzag: "Wobbly" },
  top: { bare: "Nothing", antennae: "Two antennae", antenna: "One antenna", pointyEars: "Pointy ears", roundEars: "Round ears", fins: "Fin" },
  extra: { plain: "Nothing", spots: "Spots", freckles: "Freckles", horn: "Horn", blush: "Blush" },
  skin: {
    lime: "Lime", mint: "Mint", aqua: "Aqua", sky: "Sky", periwinkle: "Periwinkle", lilac: "Lilac",
    orchid: "Orchid", bubblegum: "Bubblegum", coral: "Coral", tangerine: "Tangerine", lemon: "Lemon", silver: "Silver",
  },
  backdrop: {
    night: "Night", nebula: "Nebula", deep: "Deep sea", forest: "Forest", plum: "Plum",
    cream: "Cream", dawn: "Dawn", rose: "Rose", ice: "Ice", sand: "Sand",
  },
};

const FEATURES = Object.keys(OPTIONS) as Feature[];

/** The alien with every option the app does not know, or that is missing, put back to the default. */
export function safe(avatar: unknown): Avatar {
  const given = (avatar && typeof avatar === "object" ? avatar : {}) as Record<string, unknown>;
  const out = { ...DEFAULT_AVATAR } as Record<Feature, string>;
  for (const f of FEATURES) {
    const v = given[f];
    if (typeof v === "string" && (OPTIONS[f] as readonly string[]).includes(v)) out[f] = v;
  }
  return out as Avatar;
}

/** The option after (`dir` 1) or before (`dir` -1) the current one, wrapping round. */
export function step(avatar: Avatar, feature: Feature, dir: 1 | -1): Avatar {
  const all = OPTIONS[feature] as readonly string[];
  const i = all.indexOf(avatar[feature]);
  return { ...avatar, [feature]: all[(i + dir + all.length) % all.length] };
}

/** The option's position, counted from 1, and how many there are: "3 of 6". */
export function position(avatar: Avatar, feature: Feature): string {
  const all = OPTIONS[feature] as readonly string[];
  return `${all.indexOf(avatar[feature]) + 1} of ${all.length}`;
}

/**
 * A new random alien, never the one given. `rand` returns a number in [0, 1), like
 * `Math.random`; tests pass their own.
 */
export function reroll(current: Avatar, rand: () => number): Avatar {
  const next = {} as Record<Feature, string>;
  for (const f of FEATURES) {
    const all = OPTIONS[f];
    next[f] = all[Math.min(all.length - 1, Math.floor(rand() * all.length))];
  }
  const drawn = next as Avatar;
  return FEATURES.every((f) => drawn[f] === current[f]) ? step(drawn, "skin", 1) : drawn;
}

/** The alien in words, for screen readers: "Lime alien, round head, two googly eyes, smile, …". */
export function describe(a: Avatar): string {
  const n = LABELS.eyes[a.eyes].toLowerCase();
  const eyes = `${n} ${LABELS.look[a.look].toLowerCase()} ${a.eyes === "one" ? "eye" : "eyes"}`;
  const parts = [`${LABELS.skin[a.skin]} alien`, `${LABELS.head[a.head].toLowerCase()} head`, eyes, LABELS.mouth[a.mouth].toLowerCase()];
  if (a.top !== "bare") parts.push(LABELS.top[a.top].toLowerCase());
  if (a.extra !== "plain") parts.push(LABELS.extra[a.extra].toLowerCase());
  parts.push(`${LABELS.backdrop[a.backdrop].toLowerCase()} background`);
  return parts.join(", ");
}

/** Where the eyes sit in the 100 × 100 picture, and how big each is. */
export function eyeSpots(eyes: Avatar["eyes"]): { x: number; y: number; r: number }[] {
  switch (eyes) {
    case "one":
      return [{ x: 50, y: 50, r: 13 }];
    case "two":
      return [{ x: 38, y: 50, r: 9.5 }, { x: 62, y: 50, r: 9.5 }];
    case "three":
      return [{ x: 32, y: 53, r: 7.5 }, { x: 50, y: 45, r: 8 }, { x: 68, y: 53, r: 7.5 }];
    case "four":
      return [{ x: 28, y: 54, r: 6 }, { x: 42, y: 47, r: 6.5 }, { x: 58, y: 47, r: 6.5 }, { x: 72, y: 54, r: 6 }];
  }
}

/** A dizzy eye: a spiral of three turns from the middle of (cx, cy) out to radius r. */
export function spiral(cx: number, cy: number, r: number): string {
  const n = 40;
  const pts: string[] = [];
  for (let i = 0; i <= n; i++) {
    const t = (i / n) * Math.PI * 6;
    const rr = (i / n) * r;
    pts.push(`${(cx + rr * Math.cos(t)).toFixed(2)} ${(cy + rr * Math.sin(t)).toFixed(2)}`);
  }
  return `M${pts.join(" L")}`;
}

/** WCAG relative luminance of a `#rrggbb` colour. */
export function luminance(hex: string): number {
  const c = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
  const [r, g, b] = c.map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG contrast ratio between two `#rrggbb` colours, from 1 to 21. */
export function contrast(a: string, b: string): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** Ink or white, whichever reads better on `hex`: for a mark drawn on a swatch. */
export function inkOn(hex: string): string {
  return contrast(INK, hex) >= contrast("#ffffff", hex) ? INK : "#ffffff";
}

/** The grey of a member who left, or whom the view no longer lists. */
export const GONE_COLOR = "#8b93a7";

/** The color a member's slots and tiles take from their alien's skin. A member who left, or who is
 * not in the view, is grey. */
export function memberColor(view: { members: { idx: number; avatar: unknown }[] } | null | undefined, member: number | null): string {
  const a = member === null ? undefined : view?.members.find((m) => m.idx === member)?.avatar;
  return a ? SKIN_RGB[safe(a).skin] : GONE_COLOR;
}
