// The toolbar's choices, typed with the app's settings so a new theme or accent shows up here.
import type { AccentChoice, Theme } from "../src/lib/settings";

export type Shade = Exclude<Theme, "system">;

const shades: Record<Shade, string> = { dark: "Dark", light: "Light" };
const accents: Record<AccentChoice, string> = { album: "Album art", violet: "Violet", blue: "Blue", teal: "Teal", rose: "Rose" };

const items = (of: Record<string, string>) => Object.entries(of).map(([value, title]) => ({ value, title }));
export const THEMES = items(shades);
export const ACCENTS = items(accents);
