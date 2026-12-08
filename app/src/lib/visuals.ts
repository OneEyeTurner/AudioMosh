// The stage card's looks as pure data: the four bar styles and the seven canvas visuals, how
// they join the two settings that save them, and what room each visual needs on the card.
// `StageBars.svelte` draws the bar styles, `StageVisual.svelte` the visuals, and `StageCard.svelte`
// lays the card out from `SHAPE`.

import { BAR_STYLES } from "./bars.ts";
import type { BarStyle } from "./bars.ts";
import type { Settings } from "./settings.ts";

/** The canvas visuals the owner signed off on, in the order of the Rust enum. */
export const VISUALS = ["ribbons", "halo", "moons", "sparks", "aurora", "river", "haloRibbons"] as const;
export type Visual = (typeof VISUALS)[number];

/** One thing the stage card shows: a bar style or a visual. A member picks one for their own card. */
export type Look = BarStyle | Visual;

/** Every look in the order the button and Settings offer them: the default first, then the other
 * visuals, then the four bar styles. */
export const LOOKS: readonly Look[] = ["haloRibbons", "ribbons", "halo", "moons", "sparks", "aurora", "river", ...BAR_STYLES];

export const LOOK_LABEL: Record<Look, string> = {
  haloRibbons: "Halo + Ribbons",
  ribbons: "Ribbons",
  halo: "Halo",
  moons: "Moons",
  sparks: "Sparks",
  aurora: "Aurora",
  river: "River",
  bars: "Bars",
  mirror: "Mirror",
  peaks: "Peaks",
  wave: "Wave",
};

export function isVisual(look: Look): look is Visual {
  return (VISUALS as readonly string[]).includes(look);
}

/** The look a member has picked. `stageVisual` says which family, and `stageBars` the style of
 * the bars; two fields, because an older build resets a `stageBars` it does not know. */
export function lookOf(s: Pick<Settings, "stageVisual" | "stageBars">): Look {
  return s.stageVisual === "bars" ? s.stageBars : s.stageVisual;
}

/** What picking `look` saves. A visual leaves `stageBars` alone, so an older build still shows
 * the bar style chosen last, and the next pick of the bars comes back to it. */
export function lookPatch(look: Look): Pick<Settings, "stageVisual"> & Partial<Pick<Settings, "stageBars">> {
  return isVisual(look) ? { stageVisual: look } : { stageVisual: "bars", stageBars: look };
}

/** The look after `look`, wrapping around: what the button on the stage card does. */
export function nextLook(look: Look): Look {
  return LOOKS[(LOOKS.indexOf(look) + 1) % LOOKS.length];
}

/** What a visual needs from the card around it. Halo + Ribbons is both of its parts at once. */
export interface Shape {
  /** It rings the cover, so the row gains 10 px above and below and the cover moves 8 px in. */
  ring: boolean;
  /** It draws the glow behind the cover itself, so the cover's own blur goes. */
  ownGlow: boolean;
  /** It runs under the title, so the title moves up and the row's lower half is the visual's. */
  under: boolean;
  /** It bumps the cover with a transform on each beat. */
  thump: boolean;
}

/** The single visuals a painter draws. */
export type Part = Exclude<Visual, "haloRibbons">;

/** The painters each visual runs, back to front. */
export const PARTS: Record<Visual, readonly Part[]> = {
  ribbons: ["ribbons"],
  halo: ["halo"],
  moons: ["moons"],
  sparks: ["sparks"],
  aurora: ["aurora"],
  river: ["river"],
  haloRibbons: ["ribbons", "halo"],
};

const PART_SHAPE: Record<Part, Shape> = {
  ribbons: { ring: false, ownGlow: false, under: true, thump: false },
  halo: { ring: true, ownGlow: true, under: false, thump: true },
  moons: { ring: true, ownGlow: false, under: false, thump: false },
  sparks: { ring: true, ownGlow: true, under: false, thump: false },
  aurora: { ring: false, ownGlow: true, under: false, thump: false },
  river: { ring: false, ownGlow: false, under: true, thump: false },
};

const SHAPES = VISUALS.map((v): [Visual, Shape] => [
  v,
  PARTS[v].reduce<Shape>(
    (all, p) => ({
      ring: all.ring || PART_SHAPE[p].ring,
      ownGlow: all.ownGlow || PART_SHAPE[p].ownGlow,
      under: all.under || PART_SHAPE[p].under,
      thump: all.thump || PART_SHAPE[p].thump,
    }),
    { ring: false, ownGlow: false, under: false, thump: false },
  ),
]);
export const SHAPE = Object.fromEntries(SHAPES) as Record<Visual, Shape>;
