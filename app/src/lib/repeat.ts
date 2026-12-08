// Repeats of a queue entry, as the room holds them. Pure, so `repeat.test.ts` runs it in node.
import type { Repeat } from "./api";

/** The most plays after the one that is on or next: 10 in all, as the room allows. */
export const MAX_MORE = 9;

export const OFF: Repeat = { kind: "off" };
export const LOOP: Repeat = { kind: "loop" };

/** One more play, up to 10 in all. A loop stays a loop. */
export function oneMore(r: Repeat): Repeat {
  if (r.kind === "loop") return r;
  const more = r.kind === "times" ? r.more : 0;
  return { kind: "times", more: Math.min(more + 1, MAX_MORE) };
}

/** One play fewer, down to off. A loop stays a loop. */
export function oneFewer(r: Repeat): Repeat {
  if (r.kind !== "times") return r;
  return r.more > 1 ? { kind: "times", more: r.more - 1 } : OFF;
}

export const canAddPlay = (r: Repeat) => r.kind === "off" || (r.kind === "times" && r.more < MAX_MORE);

/** Loop on, or off again. Turning a loop on drops a count, and turning it off plays once more. */
export const toggleLoop = (r: Repeat): Repeat => (r.kind === "loop" ? OFF : LOOP);

/** The chip: "×3" for an entry that plays 3 times from now, "Loop", or "" when it plays once. */
export function repeatLabel(r: Repeat): string {
  if (r.kind === "loop") return "Loop";
  if (r.kind === "times") return `×${r.more + 1}`;
  return "";
}

/** What a screen reader hears after the title. */
export function repeatWords(r: Repeat): string {
  if (r.kind === "loop") return "loops until turned off";
  if (r.kind === "times") return `plays ${r.more + 1} times`;
  return "";
}
