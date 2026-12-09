// What reads on what: a name tag's color on the room, and the checks the color picker shows under
// a color. This module has no Svelte or Tauri imports, so `node --test` runs `legibility.test.ts`.
import { INK, color, contrast, palette, shade, type ColorRole, type Look } from "./look.ts";
import { ROOM_CORNERS } from "./theme.ts";

export type Theme = "dark" | "light";

/** The contrast an outline, a dot or a graphic needs on its ground (WCAG 1.4.11). */
const GRAPHIC = 3;
/** The contrast a face or a line of ink needs on a color (WCAG 1.4.3, for text). */
const INK_ON = 4.5;

/** The least of `measure` on the room in `theme`: on the darkest and the lightest ground it can
 * paint under a row, with any cover or none (`ROOM_CORNERS`). */
const onRoom = (theme: Theme, measure: (ground: string) => number): number =>
  Math.min(measure(ROOM_CORNERS[theme].lo), measure(ROOM_CORNERS[theme].hi));

/**
 * The color of a member's name tag and the dot by their name: their skin's hue, with its lightness
 * moved, if it must, until it reaches 3:1 on every ground the room can paint in `theme`. Lighter on
 * dark, darker on light. A skin that reads already is kept as it is.
 */
export function tagColor(skinHex: string, theme: Theme): string {
  const dir = theme === "light" ? -0.01 : 0.01;
  let hex = skinHex;
  for (let i = 1; i <= 100 && onRoom(theme, (g) => contrast(hex, g)) < GRAPHIC; i++) hex = shade(skinHex, dir * i);
  return hex;
}

/** `tagColor` of the skin `look` wears. */
export const skinTag = (look: Look, theme: Theme): string => tagColor(palette(look).skin, theme);

/** One check under a color: what it measures, how much contrast it got, and how much it needs. */
export interface Badge {
  label: string;
  ratio: number;
  min: number;
  ok: boolean;
}

const badge = (label: string, ratio: number, min: number): Badge => ({ label, ratio, min, ok: ratio >= min });

/** A skin or an outline on a ground: whichever of the two reads, since an alien draws both. */
const onGround = (skin: string, ground: string): number => Math.max(contrast(skin, ground), contrast(INK, ground));

/**
 * The checks for `byte` as the color of `role`, on the alien `look` wears. A skin must keep the face
 * readable (ink on it), stand out on its background, and make a name tag that reads in both themes.
 * A backdrop must show the alien on it. A saucer's paint must show in a dark room and a light one.
 * Any other color of the alien must keep the outline readable on it. A color that is a word, such
 * as "Natural", has nothing to measure.
 */
export function badges(role: ColorRole, byte: number, look: Look): Badge[] {
  const hex = color(role, byte).hex;
  if (!hex) return [];
  const skin = role === "skin" ? hex : (color("skin", look.skin).hex ?? hex);
  const backdrop = role === "backdrop" ? hex : (color("backdrop", look.backdrop).hex ?? hex);
  switch (role) {
    case "skin":
      return [
        badge("Face on skin", contrast(INK, skin), INK_ON),
        badge("On its background", onGround(skin, backdrop), GRAPHIC),
        badge("Name tag, dark", onRoom("dark", (g) => contrast(tagColor(skin, "dark"), g)), GRAPHIC),
        badge("Name tag, light", onRoom("light", (g) => contrast(tagColor(skin, "light"), g)), GRAPHIC),
      ];
    case "backdrop":
      return [badge("Your alien on it", onGround(skin, backdrop), GRAPHIC)];
    case "saucer.paint":
      return [
        badge("Saucer, dark room", onRoom("dark", (g) => onGround(hex, g)), GRAPHIC),
        badge("Saucer, light room", onRoom("light", (g) => onGround(hex, g)), GRAPHIC),
      ];
    case "saucer.domeTint":
    case "saucer.lightColor":
    case "saucer.trailColor":
    case "saucer.patternColor":
    case "saucer.decalColor":
      return [];
    default:
      return [badge("Outline on it", contrast(INK, hex), INK_ON)];
  }
}

/** A ratio as the badge shows it: one decimal, cut and not rounded, so a miss never reads as "3.0". */
export const ratioText = (ratio: number): string => `${(Math.floor(ratio * 10) / 10).toFixed(1)}:1`;
