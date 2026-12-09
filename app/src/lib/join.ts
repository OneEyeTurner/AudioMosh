// Joining and leaving the Multi stage, as pure rules over the room view: which button a source
// row shows, what the join offer says, and who gets the toast when a seat frees. No Svelte or
// Tauri imports, so `node --test` runs `join.test.ts`.

import { QUEUE_SOURCE, claimFor } from "./spotlight.ts";
import { MAX_STAGE } from "./seats.ts";
import { modeToast } from "./modes.ts";

export interface Key { member: number; source: number }
export interface JoinView {
  me: number;
  host: number;
  mode: { kind: string };
  seats: { key: Key }[];
  members: { idx: number; sources: { id: number; label: string }[] }[];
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
  const claim = claimFor({ ...v, stage: null });
  if (claim.kind === "share") return { source: claim.source, label: claim.label };
  if (claim.kind === "queue") return { source: QUEUE_SOURCE, label: "your queue" };
  return null;
}

/** The members whose seat is gone in `next`. */
function leavers(prev: JoinView, next: JoinView): number[] {
  return prev.seats.map((s) => s.key.member).filter((m) => !next.seats.some((s) => s.key.member === m));
}

/** Whether `next` frees a seat for me to hear about: Multi before and after, a seat gone and one
 * free, and it was not mine that went. Members who could join get the toast. */
export function seatFreed(prev: JoinView | null, next: JoinView): boolean {
  if (!prev || prev.mode.kind !== "multi" || next.mode.kind !== "multi") return false;
  if (next.seats.length >= prev.seats.length) return false;
  if (leavers(prev, next).includes(next.me)) return false;
  return joinOffer(next) !== null;
}

/** The line under a share on "Your audio" in Multi, which the row's Live state sits above. */
export function ownNote(a: { seat: number | null; taken: number; held: "nothing" | "paused" | "muted"; label: string; everything: boolean }): string | null {
  if (a.seat !== null) return `Seat ${a.seat} of ${MAX_STAGE} · not played back to you`;
  const full = a.taken >= MAX_STAGE;
  if (a.held === "nothing") return full ? "Stage full" : null;
  const subject = a.everything ? "Your players" : a.label;
  const verb = a.held === "paused" ? "paused" : "muted";
  return full ? `${subject} ${verb} · Stage full` : `${subject} ${verb} while others are on stage`;
}

/** The toast a room state starts, if any. Every member but the host hears when the mode changes: the
 * mode's name and rule, with a button to join when Multi has a free seat and I have something to
 * join with. Members who could join hear when a seat frees, except the one who left it. `offer` is
 * what the button joins with. */
export interface Notice { text: string; offer: { source: number; label: string } | null }

export function multiNotice(prev: JoinView | null, next: JoinView): Notice | null {
  const offer = joinOffer(next);
  if (prev && prev.mode.kind !== next.mode.kind) {
    if (next.me === next.host) return null;
    // `modeToast` takes the mode's key, which the view's kind is.
    return { text: modeToast(next.mode.kind as Parameters<typeof modeToast>[0]), offer: next.mode.kind === "multi" ? offer : null };
  }
  return seatFreed(prev, next) ? { text: "A seat on stage is free.", offer } : null;
}
