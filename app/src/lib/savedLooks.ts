// The three saved looks: the rules for naming one, keeping one and saying what its button does.
// Each function returns new slots and leaves the old ones alone. This module has no Svelte or Tauri
// imports, so `node --test` runs `savedLooks.test.ts`.

import { SAVED_LOOK_COUNT, plausibleText, type SavedLook, type SavedLooks } from "./settings.ts";

/** The longest name a saved look takes. `mosh-core`'s `look_name` counts code points, so a name
 * is at most this many characters as a reader counts them (graphemes) and never more code points. */
export const MAX_SAVED_NAME = 24;

const segmenter = new Intl.Segmenter(undefined, { granularity: "grapheme" });

/** `raw` cut to the last whole character that fits: at most 24 graphemes and 24 code points. A
 * family emoji of seven code points or a flag of two is kept whole or dropped whole, never split.
 * Spaces stay, so a name can be typed word by word. */
export function limitName(raw: string): string {
  let out = "";
  let chars = 0;
  let points = 0;
  for (const { segment } of segmenter.segment(raw)) {
    const n = [...segment].length;
    if (chars + 1 > MAX_SAVED_NAME || points + n > MAX_SAVED_NAME) break;
    out += segment;
    chars += 1;
    points += n;
  }
  return out;
}

/** `raw` as a name: trimmed, cut to a whole 24 characters, or null when nothing readable is left or
 * it holds a control or text direction character. */
export function cleanName(raw: string): string | null {
  const name = limitName(raw.trim()).trim();
  return plausibleText(name, MAX_SAVED_NAME) ? name : null;
}

/** The name a look gets when it is saved to an empty place. */
export const defaultName = (i: number): string => `Look ${i + 1}`;

/** Whether two looks are the same 19 bytes. */
export const sameBytes = (a: readonly number[], b: readonly number[]): boolean => a.length === b.length && a.every((x, i) => x === b[i]);

/** Whether a place holds the look being worn. */
export const isWorn = (slot: SavedLook | null, worn: readonly number[]): boolean => slot !== null && sameBytes(slot.look, worn);

function set(slots: SavedLooks, i: number, next: SavedLook | null): SavedLooks {
  if (!Number.isInteger(i) || i < 0 || i >= SAVED_LOOK_COUNT) return slots;
  const out = [...slots] as SavedLooks;
  out[i] = next;
  return out;
}

/** The look `bytes` kept in place `i`: under the name already there, else "Look 3". */
export function keep(slots: SavedLooks, i: number, bytes: readonly number[]): SavedLooks {
  return set(slots, i, { name: slots[i]?.name ?? defaultName(i), look: [...bytes] });
}

/** Place `i` under a new name, or null when `raw` is not a name or nothing is kept there. */
export function rename(slots: SavedLooks, i: number, raw: string): SavedLooks | null {
  const name = cleanName(raw);
  const slot = slots[i];
  return name && slot ? set(slots, i, { ...slot, name }) : null;
}

/** Place `i` emptied. */
export const remove = (slots: SavedLooks, i: number): SavedLooks => set(slots, i, null);

/** What a place's button is called: "Wear saved look 2, Party night, wearing now". */
export const wearLabel = (i: number, slot: SavedLook, worn: boolean): string => `Wear saved look ${i + 1}, ${slot.name}${worn ? ", wearing now" : ""}`;
export const keepLabel = (i: number): string => `Save the look you're wearing as saved look ${i + 1}`;
export const emptyLabel = (i: number): string => `Saved look ${i + 1} is empty`;
export const moreLabel = (i: number): string => `More for saved look ${i + 1}`;
