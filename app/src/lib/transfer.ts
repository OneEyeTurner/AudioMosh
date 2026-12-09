// What the crown menu offers for a member, and what its confirm says, as plain functions so
// `node --test` runs `transfer.test.ts`.
import { iso } from "./notice.ts";

export type HostMenuItem =
  | { kind: "now" | "next"; disabled: false }
  /** An away member can neither take the room nor be heir: the item stays focusable and says why. */
  | { kind: "now" | "next"; disabled: true; why: string };

/** The items of the crown menu on another member's row while I host. The current heir has no
 * "Make next host": it already is. */
export function hostMenuItems(m: { idx: number; name: string; away: boolean }, heir: number | null): HostMenuItem[] {
  const state = m.away
    ? ({ disabled: true, why: `Reconnecting. Wait until ${iso(m.name)} is back.` } as const)
    : ({ disabled: false } as const);
  return m.idx === heir ? [{ kind: "now", ...state }] : [{ kind: "now", ...state }, { kind: "next", ...state }];
}

/** The confirm's lines, in order. A line for a knock or Discord appears only when it holds. */
export function transferConfirmLines(to: string, waiting: string[], askToJoin: boolean): string[] {
  const lines = [
    `${iso(to)} gets the host's controls: the mode, Kick, invite links and the next host.`,
    `Your invite links stop working. ${iso(to)} makes new ones.`,
  ];
  if (waiting.length === 1) lines.push(`${iso(waiting[0])} is waiting to be let in. ${iso(waiting[0])} will need a new link from ${iso(to)}.`);
  else if (waiting.length > 1) lines.push(`${waiting.length} people are waiting to be let in. They will need a new link from ${iso(to)}.`);
  if (askToJoin) lines.push("Ask to Join leaves your Discord profile.");
  lines.push("You stay in the room with your shares and songs.");
  return lines;
}
