// A member's saucer: five named choices, like the alien's eight. Only the choices travel (five
// bytes, `mosh_core::saucer`), and every app draws the saucer from them. A member who never picked
// one flies `fromAlien`, the same on every screen. This module has no Svelte or Tauri imports, so
// `node --test` runs `saucer.test.ts`.
import { OPTIONS as ALIEN, type Avatar } from "./avatar.ts";

/** Every option of each part, in the order `mosh-core` numbers them on the wire. */
export const SAUCER = {
  hull: ["classic", "flat", "ringed", "pod"],
  paint: ["silver", "steel", "cobalt", "mint", "lilac", "peach", "cherry", "gold", "sea", "snow"],
  lights: ["lemon", "cyan", "pink", "lime", "white", "rainbow"],
  dome: ["clear", "mint", "rose", "amber", "violet", "open"],
  trim: ["plain", "stripe", "checks", "flames", "stars"],
} as const;

export type SaucerPart = keyof typeof SAUCER;
export type Saucer = { [P in SaucerPart]: (typeof SAUCER)[P][number] };

export const PARTS = Object.keys(SAUCER) as SaucerPart[];

export const DEFAULT_SAUCER: Saucer = { hull: "classic", paint: "silver", lights: "lemon", dome: "clear", trim: "plain" };

export const PAINT_RGB: Record<Saucer["paint"], string> = {
  silver: "#cbd5e1", steel: "#94a3b8", cobalt: "#60a5fa", mint: "#6ee7b7", lilac: "#c4b5fd",
  peach: "#fdba74", cherry: "#fb7185", gold: "#facc15", sea: "#2dd4bf", snow: "#f1f5f9",
};
export const LIGHT_RGB: Record<Exclude<Saucer["lights"], "rainbow">, string> = {
  lemon: "#fde047", cyan: "#67e8f9", pink: "#f9a8d4", lime: "#bef264", white: "#ffffff",
};
export const RAINBOW: readonly string[] = ["#f87171", "#fb923c", "#fde047", "#4ade80", "#60a5fa", "#c084fc"];
export const DOME_RGB: Record<Exclude<Saucer["dome"], "open">, string> = {
  clear: "#e0f2fe", mint: "#a7f3d0", rose: "#fecdd3", amber: "#fde68a", violet: "#ddd6fe",
};

/** Each part's name in the maker. */
export const PART_LABEL: Record<SaucerPart, string> = { hull: "Saucer", paint: "Paint", lights: "Lights", dome: "Dome", trim: "Trim" };
/** What each stepper's buttons say they change, read as "Next saucer shape". */
export const PART_STEP: Record<SaucerPart, string> = { hull: "saucer shape", paint: "paint", lights: "lights", dome: "dome", trim: "trim" };

/** Each option's name, as the maker shows it and a screen reader says it. */
export const LABELS: { [P in SaucerPart]: Record<Saucer[P], string> } = {
  hull: { classic: "Classic", flat: "Flat disc", ringed: "Ringed", pod: "Pod" },
  paint: { silver: "Silver", steel: "Steel", cobalt: "Cobalt", mint: "Mint", lilac: "Lilac", peach: "Peach", cherry: "Cherry", gold: "Gold", sea: "Sea", snow: "Snow" },
  lights: { lemon: "Lemon", cyan: "Cyan", pink: "Pink", lime: "Lime", white: "White", rainbow: "Rainbow" },
  dome: { clear: "Clear", mint: "Mint", rose: "Rose", amber: "Amber", violet: "Violet", open: "Open top" },
  trim: { plain: "Nothing", stripe: "Stripe", checks: "Checks", flames: "Flames", stars: "Stars" },
};

/** The rim the lights and the trim sit on, in the saucer's 120 x 100 box, by hull. */
export const RIM = {
  classic: { cy: 70, rx: 54, ry: 11 },
  flat: { cy: 71, rx: 58, ry: 8 },
  ringed: { cy: 72, rx: 36, ry: 13 },
  pod: { cy: 72, rx: 40, ry: 12 },
} as const satisfies Record<Saucer["hull"], { cy: number; rx: number; ry: number }>;

const pick = <T>(all: readonly T[], i: number): T => all[i % all.length];

/** The saucer of a member who never picked one: drawn from its alien, the same on every screen.
 * `Saucer::from_alien` in `mosh-core` does the same sum. */
export function fromAlien(a: Avatar): Saucer {
  const at = (f: keyof Avatar) => (ALIEN[f] as readonly string[]).indexOf(a[f]);
  return {
    hull: pick(SAUCER.hull, at("head")),
    paint: pick(SAUCER.paint, at("skin") + 3),
    lights: pick(SAUCER.lights, at("backdrop")),
    // Never the open top: it is a choice, not a default.
    dome: pick(SAUCER.dome.slice(0, 5), at("eyes")),
    trim: pick(SAUCER.trim, at("extra")),
  };
}

/** The saucer with every part the app does not know, or that is missing, taken from `fromAlien`:
 * what `Looks::saucer` does in Rust. */
export function safeSaucer(saucer: unknown, avatar: Avatar): Saucer {
  const given = (saucer && typeof saucer === "object" ? saucer : {}) as Record<string, unknown>;
  const out = fromAlien(avatar) as Record<SaucerPart, string>;
  for (const p of PARTS) {
    const v = given[p];
    if (typeof v === "string" && (SAUCER[p] as readonly string[]).includes(v)) out[p] = v;
  }
  return out as Saucer;
}

/** The option after (`dir` 1) or before (`dir` -1) the current one, wrapping round. */
export function stepSaucer(s: Saucer, part: SaucerPart, dir: 1 | -1): Saucer {
  const all = SAUCER[part] as readonly string[];
  const i = all.indexOf(s[part]);
  return { ...s, [part]: all[(i + dir + all.length) % all.length] };
}

/** The option's position, counted from 1, and how many there are: "2 of 4". */
export function positionOf(s: Saucer, part: SaucerPart): string {
  const all = SAUCER[part] as readonly string[];
  return `${all.indexOf(s[part]) + 1} of ${all.length}`;
}

/** An option's name. */
export const labelOf = <P extends SaucerPart>(part: P, option: Saucer[P]): string => (LABELS[part] as Record<string, string>)[option];

/** A new random saucer. `rand` returns a number in [0, 1), like `Math.random`; tests pass their own. */
export function randomSaucer(rand: () => number): Saucer {
  const out = {} as Record<SaucerPart, string>;
  for (const p of PARTS) {
    const all = SAUCER[p];
    out[p] = all[Math.min(all.length - 1, Math.floor(rand() * all.length))];
  }
  return out as Saucer;
}

/** The saucer in words, for screen readers: "Cobalt classic saucer, rainbow lights, clear dome, trim: stars". */
export function describeSaucer(s: Saucer): string {
  const l = (p: SaucerPart) => labelOf(p, s[p] as never).toLowerCase();
  return `${labelOf("paint", s.paint)} ${l("hull")} saucer, ${l("lights")} lights, ${l("dome")} dome, trim: ${l("trim")}`;
}

/** Whether two saucers are the same choices. */
export const sameSaucer = (a: Saucer, b: Saucer): boolean => PARTS.every((p) => a[p] === b[p]);
