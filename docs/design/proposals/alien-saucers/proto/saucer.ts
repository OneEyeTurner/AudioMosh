// The proposed saucer: five named choices, like the alien's eight. Only the choices would travel,
// five bytes on the wire, and every member's app draws the saucer from them. A member who never
// picked one (a settings file from 0.4.0, the `mosh` CLI) flies `fromAlien`, the same everywhere.
import type { Avatar } from "../../../../../app/src/lib/avatar";
import { OPTIONS as ALIEN } from "../../../../../app/src/lib/avatar";

export const SAUCER = {
  hull: ["classic", "flat", "ringed", "pod"],
  paint: ["silver", "steel", "cobalt", "mint", "lilac", "peach", "cherry", "gold", "sea", "snow"],
  lights: ["lemon", "cyan", "pink", "lime", "white", "rainbow"],
  dome: ["clear", "mint", "rose", "amber", "violet", "open"],
  trim: ["plain", "stripe", "checks", "flames", "stars"],
} as const;

export type SaucerFeature = keyof typeof SAUCER;
export type Saucer = { [F in SaucerFeature]: (typeof SAUCER)[F][number] };

export const DEFAULT_SAUCER: Saucer = { hull: "classic", paint: "silver", lights: "lemon", dome: "clear", trim: "plain" };

export const PAINT_RGB: Record<Saucer["paint"], string> = {
  silver: "#cbd5e1", steel: "#94a3b8", cobalt: "#60a5fa", mint: "#6ee7b7", lilac: "#c4b5fd",
  peach: "#fdba74", cherry: "#fb7185", gold: "#facc15", sea: "#2dd4bf", snow: "#f1f5f9",
};
export const LIGHT_RGB: Record<Exclude<Saucer["lights"], "rainbow">, string> = {
  lemon: "#fde047", cyan: "#67e8f9", pink: "#f9a8d4", lime: "#bef264", white: "#ffffff",
};
export const RAINBOW = ["#f87171", "#fb923c", "#fde047", "#4ade80", "#60a5fa", "#c084fc"];
export const DOME_RGB: Record<Exclude<Saucer["dome"], "open">, string> = {
  clear: "#e0f2fe", mint: "#a7f3d0", rose: "#fecdd3", amber: "#fde68a", violet: "#ddd6fe",
};

export const SAUCER_LABEL: Record<SaucerFeature, string> = { hull: "Saucer", paint: "Paint", lights: "Lights", dome: "Dome", trim: "Trim" };
export const SAUCER_LABELS: { [F in SaucerFeature]: Record<Saucer[F], string> } = {
  hull: { classic: "Classic", flat: "Flat disc", ringed: "Ringed", pod: "Pod" },
  paint: { silver: "Silver", steel: "Steel", cobalt: "Cobalt", mint: "Mint", lilac: "Lilac", peach: "Peach", cherry: "Cherry", gold: "Gold", sea: "Sea", snow: "Snow" },
  lights: { lemon: "Lemon", cyan: "Cyan", pink: "Pink", lime: "Lime", white: "White", rainbow: "Rainbow" },
  dome: { clear: "Clear", mint: "Mint", rose: "Rose", amber: "Amber", violet: "Violet", open: "Open top" },
  trim: { plain: "Nothing", stripe: "Stripe", checks: "Checks", flames: "Flames", stars: "Stars" },
};

const pick = <T>(all: readonly T[], i: number) => all[i % all.length];

/** The saucer of a member that sent none: drawn from its alien, so every screen shows the same. */
export function fromAlien(a: Avatar): Saucer {
  const at = <F extends keyof typeof ALIEN>(f: F) => (ALIEN[f] as readonly string[]).indexOf(a[f]);
  return {
    hull: pick(SAUCER.hull, at("head")),
    paint: pick(SAUCER.paint, at("skin") + 3),
    lights: pick(SAUCER.lights, at("backdrop")),
    dome: pick(SAUCER.dome.slice(0, 5), at("eyes")),
    trim: pick(SAUCER.trim, at("extra")),
  };
}

export function stepSaucer(s: Saucer, f: SaucerFeature, dir: 1 | -1): Saucer {
  const all = SAUCER[f] as readonly string[];
  const i = all.indexOf(s[f]);
  return { ...s, [f]: all[(i + dir + all.length) % all.length] };
}

export function describeSaucer(s: Saucer): string {
  const parts = [`${SAUCER_LABELS.paint[s.paint]} ${SAUCER_LABELS.hull[s.hull].toLowerCase()} saucer`, `${SAUCER_LABELS.lights[s.lights].toLowerCase()} lights`];
  parts.push(s.dome === "open" ? "open top" : `${SAUCER_LABELS.dome[s.dome].toLowerCase()} dome`);
  if (s.trim !== "plain") parts.push(SAUCER_LABELS.trim[s.trim].toLowerCase());
  return parts.join(", ");
}
