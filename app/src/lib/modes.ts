// The room modes' names and rules, and the toast a member gets when the host switches modes.
// Pure, so `node --test` runs `modes.test.ts`.

import type { ModeKind } from "./api";

export const MODE_LABEL: Record<ModeKind, string> = {
  open: "Open",
  elected: "Elected",
  roundRobin: "Round robin",
  queue: "Queue",
  multi: "Multi",
};

/** What each mode does, in one line. The header's tooltips, the toast and the members' note read it. */
export const MODE_RULE: Record<ModeKind, string> = {
  open: "Anyone puts a share on stage",
  elected: "The most votes hold the stage",
  roundRobin: "Each member plays in turn",
  queue: "Queued songs play in turn, one each",
  multi: "Up to four play at once",
};

/** The modes in the header's order. */
export const MODES: readonly ModeKind[] = ["open", "elected", "roundRobin", "queue", "multi"];

/** "Multi: up to four play at once." The toast every member but the host gets when the mode changes. */
export function modeToast(kind: ModeKind): string {
  const rule = MODE_RULE[kind];
  return `${MODE_LABEL[kind]}: ${rule[0].toLowerCase()}${rule.slice(1)}.`;
}
