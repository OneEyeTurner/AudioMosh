import { claimFor } from "./spotlight.ts";
import { QUEUE_SOURCE } from "./util.ts";
import { MAX_STAGE } from "./seats.ts";
import { modeNotice } from "./modes.ts";
import type { ModeKind } from "./api.ts";

export interface Key { member: number; source: number }
export interface JoinView {
  me: number;
  host: number;
  mode: { kind: ModeKind };
  modeBy: number | null;
  seats: { key: Key }[];
  members: { idx: number; name: string; sources: { id: number; label: string }[] }[];
  queue: { id: number; owner: number; title: string }[];
}

const same = (a: Key, member: number, source: number) => a.member === member && a.source === source;

/** The seat `member`'s stream holds, counting from 1, or null. */
export function seatNumber(v: Pick<JoinView, "seats">, member: number, source: number): number | null {
  const i = v.seats.findIndex((s) => same(s.key, member, source));
  return i < 0 ? null : i + 1;
}

/** The button on one source row. `join` and `swap` take the seat, `leave` gives it up, `full` is
 * disabled because four seats are taken. `none` is every row that is not my own source, or any
 * row outside Multi. */
export type RowAction = "join" | "leave" | "swap" | "full" | "none";

export interface RowState {
  action: RowAction;
  /** The source holds a seat, whoever owns it. */
  onStage: boolean;
  /** Its seat, counting from 1. */
  seat: number | null;
}

export function rowState(v: JoinView, member: number, source: number): RowState {
  const seat = seatNumber(v, member, source);
  const onStage = seat !== null;
  if (v.mode.kind !== "multi" || member !== v.me) return { action: "none", onStage, seat };
  if (onStage) return { action: "leave", onStage, seat };
  if (v.seats.some((s) => s.key.member === v.me)) return { action: "swap", onStage, seat };
  return { action: v.seats.length >= MAX_STAGE ? "full" : "join", onStage, seat };
}

/** What Join on the free-seat strip and the toast does for me: the source and the name the button
 * carries, "Join with Spotify" or "Join with your queue". Null when I cannot join: another mode,
 * a seat of my own, no free seat, or nothing to join with. */
export function joinOffer(v: JoinView): { source: number; label: string } | null {
  if (v.mode.kind !== "multi" || v.seats.length >= MAX_STAGE) return null;
  if (v.seats.some((s) => s.key.member === v.me)) return null;
  const claim = claimFor(v);
  if (claim.kind === "share") return { source: claim.source, label: claim.label };
  if (claim.kind === "queue") return { source: QUEUE_SOURCE, label: "your queue" };
  return null;
}

function leavers(prev: JoinView, next: JoinView): number[] {
  return prev.seats.map((s) => s.key.member).filter((m) => !next.seats.some((s) => s.key.member === m));
}

/** Who took a seat and who gave one up between two Multi states, in seat order. It counts members,
 * not streams, so a swap is neither. Nothing on a mode change. The member whose seat the host took
 * (`takenOff`) hears the toast for it instead, so it is not among those who left. */
export function seatMoves(prev: JoinView | null, next: JoinView, takenOff: Key | null = null): { joined: number[]; left: number[] } {
  if (!prev || prev.mode.kind !== "multi" || next.mode.kind !== "multi") return { joined: [], left: [] };
  return { joined: leavers(next, prev), left: leavers(prev, next).filter((m) => m !== takenOff?.member) };
}

/** My seat the host took off the stage: mine in `prev` and gone in `next` while Multi stays, with
 * its share still live or its queue still holding a track, and not the one I gave up (`gaveUp`).
 * Null for anything else: a swap, a share that stopped, a queue that ran out, a mode change, or
 * a host who left its own seat. */
export function takenOff(prev: JoinView | null, next: JoinView, gaveUp: Key | null): Key | null {
  if (!prev || prev.mode.kind !== "multi" || next.mode.kind !== "multi" || next.me === next.host) return null;
  const was = prev.seats.find((s) => s.key.member === prev.me)?.key;
  if (!was || next.seats.some((s) => s.key.member === next.me)) return null;
  if (gaveUp && same(gaveUp, was.member, was.source)) return null;
  const still =
    was.source === QUEUE_SOURCE
      ? next.queue.some((e) => e.owner === next.me)
      : !!next.members.find((m) => m.idx === next.me)?.sources.some((s) => s.id === was.source);
  return still ? was : null;
}

/** Whether `next` frees a seat for me to hear about: Multi before and after, a seat gone and one
 * free, and it was not mine that went. Members who could join get the toast. */
export function seatFreed(prev: JoinView | null, next: JoinView): boolean {
  if (!prev || prev.mode.kind !== "multi" || next.mode.kind !== "multi") return false;
  if (next.seats.length >= prev.seats.length) return false;
  if (leavers(prev, next).includes(next.me)) return false;
  return joinOffer(next) !== null;
}

/** The seat another of my sources holds while `source` has none, counting from 1, and what holds
 * it: "Your queue", or a share's label. Null outside Multi or with no seat of mine. */
export function otherSeat(v: JoinView, source: number): { seat: number; label: string } | null {
  if (v.mode.kind !== "multi") return null;
  const i = v.seats.findIndex((s) => s.key.member === v.me && s.key.source !== source);
  if (i < 0) return null;
  const held = v.seats[i].key.source;
  const label = held === QUEUE_SOURCE ? "Your queue" : (v.members.find((m) => m.idx === v.me)?.sources.find((s) => s.id === held)?.label ?? "Your share");
  return { seat: i + 1, label };
}

/** The line under a share on "Your audio" in Multi, which the row's Live state sits above. `other`
 * is the seat another of my sources holds ([`otherSeat`]). */
export function ownNote(a: { seat: number | null; other?: { seat: number; label: string } | null; taken: number; held: "nothing" | "paused" | "muted"; label: string; everything: boolean }): string | null {
  if (a.seat !== null) return `Seat ${a.seat} of ${MAX_STAGE} · not played back to you`;
  if (a.other) return `${a.other.label} holds seat ${a.other.seat}`;
  const full = a.taken >= MAX_STAGE;
  if (a.held === "nothing") return full ? "Stage full" : null;
  const subject = a.everything ? "Your players" : a.label;
  const verb = a.held === "paused" ? "paused" : "muted";
  return full ? `${subject} ${verb} · Stage full` : `${subject} ${verb} while others are on stage`;
}

/** The toast a room state starts, if any. A member hears when someone else changes the mode, with a
 * button to join when Multi has a free seat and they have something to join with. Members who could
 * join hear when a seat frees, except the one who left it. `offer` is what the button joins with. */
export interface Notice { text: string; offer: { source: number; label: string } | null }

export function multiNotice(prev: JoinView | null, next: JoinView): Notice | null {
  const offer = joinOffer(next);
  if (prev && prev.mode.kind !== next.mode.kind) {
    const text = modeNotice(prev, next);
    return text === null ? null : { text, offer: next.mode.kind === "multi" ? offer : null };
  }
  return seatFreed(prev, next) ? { text: "A seat on stage is free.", offer } : null;
}
