/** Invite links the OS handed the app. The ticket stays in Rust: the UI sees the host device's
 * fingerprint and when the link arrived, and joins with the invite's id. */

export interface InviteView { id: number; host: string; atMs: number; lapsesInMs: number }
export interface InboxView { pending: InviteView | null; offered: InviteView | null; version: number }
export type Arrived = "pending" | "offered" | "same" | "invalid";
export interface LinkEvent { arrived: Arrived; inbox: InboxView }

export const EMPTY_INBOX: InboxView = { pending: null, offered: null, version: 0 };
/** Choices ignore clicks this long after the invites change, so nothing swaps under the pointer. */
export const CLICK_GUARD_MS = 400;
export const INVALID_LINK = "That invite link is not valid.";

/** What to tell the user about a link that arrived, given where the app is. */
export function linkMessage(arrived: Arrived, phase: "lobby" | "connecting" | "room"): { text: string; kind: "error" | "info" } | null {
  if (arrived === "invalid") return { text: INVALID_LINK, kind: "error" };
  if (arrived === "same" || phase === "lobby") return null;
  return { text: "You opened an invite link. Leave this room to use it.", kind: "info" };
}

/** "21:04" in the user's locale. */
export function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

/** Whether a click lands too soon after the invites changed. */
export function tooSoon(changedAt: number, now: number): boolean {
  return now - changedAt < CLICK_GUARD_MS;
}

/** Whether `next` may replace `shown`: a reply that a newer view overtook may not. */
export function newer(next: InboxView, shown: InboxView): boolean {
  return next.version >= shown.version;
}

/** When to ask Rust for the inbox again: just after the first invite on screen lapses. */
export function lapseDelay(v: InboxView): number | null {
  const lapse = Math.min(v.pending?.lapsesInMs ?? Infinity, v.offered?.lapsesInMs ?? Infinity);
  return Number.isFinite(lapse) ? lapse + 100 : null;
}
