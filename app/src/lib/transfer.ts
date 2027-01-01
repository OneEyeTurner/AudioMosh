import { iso } from "./notice.ts";

export type HostMenuItem =
  | { kind: "now" | "next"; disabled: false }
  | { kind: "now" | "next"; disabled: true; why: string };

export function hostMenuItems(m: { idx: number; name: string; away: boolean }, heir: number | null): HostMenuItem[] {
  const state = m.away
    ? ({ disabled: true, why: `Reconnecting. Wait until ${iso(m.name)} is back.` } as const)
    : ({ disabled: false } as const);
  return m.idx === heir ? [{ kind: "now", ...state }] : [{ kind: "now", ...state }, { kind: "next", ...state }];
}

/** The Next host chip's title, for whoever reads it: the host, the next host itself or anyone else. */
export function nextHostTitle(me: number, host: number, next: number, hostName: string): string {
  if (me === host) return "Hosts the room when you leave";
  return `${me === next ? "You host" : "Hosts"} the room when ${iso(hostName)} leaves`;
}

export function transferConfirmLines(to: string, waiting: string[], askToJoin: boolean): string[] {
  const lines = [
    `${iso(to)} gets the host's controls: the mode lock, Kick, invite links and the next host.`,
    `Your invite links stop working. ${iso(to)} makes new ones.`,
  ];
  if (waiting.length === 1) lines.push(`${iso(waiting[0])} is waiting to be let in. ${iso(waiting[0])} will need a new link from ${iso(to)}.`);
  else if (waiting.length > 1) lines.push(`${waiting.length} people are waiting to be let in. They will need a new link from ${iso(to)}.`);
  if (askToJoin) lines.push(`Your Join button leaves your Discord profile. ${iso(to)}'s shows there instead if ${iso(to)} shares it.`);
  lines.push("You stay in the room with your shares and songs.");
  return lines;
}
