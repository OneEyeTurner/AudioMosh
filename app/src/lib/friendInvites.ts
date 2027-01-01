/** Inviting a Discord friend into a room, as the UI sees it. Rust decides who is listed, in what
 * order, and sends the pictures; the page never gets a Discord id. */
import type { FriendSeen } from "./friends.ts";
import { iso } from "./notice.ts";

/** Where an online friend is. `host` is null when that room's host is not a friend who answered. */
export type Where = { kind: "open" } | { kind: "room"; host: string | null };
/** What the row's button is. "update": their app is too old to take a member's invite. */
export type Offer = "invite" | "invited" | "update";
export interface OnlineFriend extends FriendSeen { where: Where; offer: Offer }
/** Why nobody can be invited right now. "host": the host has not let members invite (or runs an older app). */
export type Blocked = "full" | "host" | null;
export type InviteFriendsView =
  | { kind: "signedOut" }
  | { kind: "friends"; online: OnlineFriend[]; offline: FriendSeen[]; blocked: Blocked; looking: boolean };
/** Whose room an invite is to. "own": the inviter hosts it. "member": the inviter is a guest there; `host` names the host when it is a friend of mine who answered. */
export type InviteTo = { kind: "own" } | { kind: "member"; host: string | null };
export interface FriendInviteView { from: FriendSeen; to: InviteTo; count: number; cap: number; expiresMs: number }

export const whereLine = (w: Where) =>
  w.kind === "open" ? "AudioMosh open" : w.host === null ? "In a room" : `In ${iso(w.host)}'s room`;

export const BLOCKED_NOTE: Record<Exclude<Blocked, null>, string> = {
  full: "Room is full. You can invite a friend when someone leaves.",
  host: "The host has not let members invite friends.",
};

/** The friends whose name or handle holds `query`, in the order given. */
export function search<T extends FriendSeen>(friends: T[], query: string): T[] {
  const q = query.trim().toLowerCase();
  return q ? friends.filter((f) => f.name.toLowerCase().includes(q) || f.handle.toLowerCase().includes(q)) : friends;
}

export const countLine = (n: number) => (n === 0 ? "No friends found" : n === 1 ? "1 friend found" : `${n} friends found`);

/** How many rows a section of the modal shows before it folds the rest. */
export const ROWS_SHOWN = 8;

export function foldRows<T>(rows: T[], expanded: boolean): { shown: T[]; hidden: number } {
  const shown = expanded ? rows : rows.slice(0, ROWS_SHOWN);
  return { shown, hidden: rows.length - shown.length };
}

export const moreRowsLabel = (hidden: number) => `Show ${hidden} more`;

/** What follows the inviter's name on a card, in parts, so the page can isolate the host's. */
export function inviteSentence(to: InviteTo): { before: string; host: string | null; after: string; mayWait: boolean } {
  if (to.kind === "own") return { before: "invited you to their room", host: null, after: "", mayWait: false };
  if (to.host === null) return { before: "invited you to a room", host: null, after: "", mayWait: true };
  return { before: "invited you to ", host: to.host, after: "'s room", mayWait: false };
}

/** Join's second press, for a host whose room has `others` in it. `next` takes the room over,
 * and with nobody who can, it ends. */
export const leaveRoomLabel = (others: number, next: string | null) =>
  next === null ? `Join and end your room for ${others} ${others === 1 ? "other" : "others"}?` : `Join and hand your room to ${iso(next)}?`;

/** The cards that show at `now`: Rust may say nothing when an invite runs out. `moved` when a card
 * came, went or changed place since `shown`, and `waitMs` until the next one runs out. */
export function settleFriendCards(invites: FriendInviteView[], shown: FriendInviteView[], now: number) {
  const cards = invites.filter((i) => i.expiresMs > now);
  const moved = cards.length !== shown.length || cards.some((c, i) => c.from.key !== shown[i].from.key);
  const waitMs = cards.length ? Math.min(...cards.map((c) => c.expiresMs)) - now : null;
  return { cards, moved, waitMs };
}

/** A room shows this many invite cards, so a run of invites cannot push the stage off the window. */
export const ROOM_INVITE_CARDS = 2;
export const moreInvitesLine = (hidden: number) => `${hidden} more ${hidden === 1 ? "invite waits" : "invites wait"} behind these.`;
