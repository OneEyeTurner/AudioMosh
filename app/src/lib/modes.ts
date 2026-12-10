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

/** The open mode chip's groups: the modes that hand the stage on one at a time, and Multi, which seats several at once. */
export const MODE_GROUPS: readonly { id: "one" | "all"; label: string; modes: readonly ModeKind[] }[] = [
  { id: "one", label: "One at a time", modes: ["open", "elected", "roundRobin", "queue"] },
  { id: "all", label: "Everyone at once", modes: ["multi"] },
];
