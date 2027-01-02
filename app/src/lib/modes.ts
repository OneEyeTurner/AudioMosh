import type { MemberView, ModeKind, RoomView } from "./api";
import { iso } from "./notice.ts";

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

/** Whether this member may change the mode and round robin's rule. */
export const canChangeMode = (v: { me: number; host: number; modeLocked: boolean }) => v.me === v.host || !v.modeLocked;

/** The modes in the header's order. */
export const MODES: readonly ModeKind[] = ["open", "elected", "roundRobin", "queue", "multi"];

/** What to say when the mode changed between two views of my room, or null: nothing changed, or I
 * changed it. */
export function modeNotice(prev: { mode: { kind: ModeKind } } | null, next: Pick<RoomView, "me" | "modeBy"> & { mode: { kind: ModeKind }; members: Pick<MemberView, "idx" | "name">[] }): string | null {
  if (!prev || prev.mode.kind === next.mode.kind || next.modeBy === next.me) return null;
  const who = next.members.find((m) => m.idx === next.modeBy);
  const label = MODE_LABEL[next.mode.kind];
  return who ? `${iso(who.name)} changed the mode to ${label}.` : `The mode is now ${label}.`;
}

/** The open mode chip's groups: the modes that hand the stage on one at a time, and Multi, which seats several at once. */
export const MODE_GROUPS: readonly { id: "one" | "all"; label: string; modes: readonly ModeKind[] }[] = [
  { id: "one", label: "One at a time", modes: ["open", "elected", "roundRobin", "queue"] },
  { id: "all", label: "Everyone at once", modes: ["multi"] },
];
