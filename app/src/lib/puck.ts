import { seatWords, type Row } from "./ready.ts";

/** Below this width (px) the list starts folded to pucks, as the row grid drops to two lines. */
export const FOLD_BELOW = 720;

/** Whether the list starts folded, read once when it opens. The member's own choice holds after. */
export const startsFolded = (width: number): boolean => width < FOLD_BELOW;

/** The puck button's accessible name: it unfolds the list and marks this row. */
export function puckName(who: string, mine: boolean, queue: boolean, label: string): string {
  const what = queue ? "queue" : label;
  return mine ? `Show your ${what}` : `Show ${who}'s ${what}`;
}

/** The mode's mark on a puck: the text that shows, and what a screen reader hears for it. */
export interface PuckMark { text: string; sr: string }

export function puckMark(row: Row): PuckMark | null {
  if (row.starting) return { text: "Starting…", sr: "Starting" };
  if (row.state === "stage") return { text: "", sr: row.mark?.kind === "seat" ? `On stage, ${seatWords(row.mark.n)}` : "On stage" };
  if (row.state === "next") return { text: "Next", sr: "Next" };
  const m = row.mark;
  if (m?.kind === "votes") return { text: String(m.n), sr: m.n === 1 ? "1 vote" : `${m.n} votes` };
  if (m?.kind === "turn") return { text: `Turn ${m.turns[0]}`, sr: m.turns.length > 1 ? `Turns ${m.turns.join(", ")}` : `Turn ${m.turns[0]}` };
  if (m?.kind === "place") return { text: `#${m.n}`, sr: `Number ${m.n} in the queue` };
  if (m?.kind === "seat") return { text: `Seat ${m.n}`, sr: seatWords(m.n) };
  return null;
}
