/** Inviting a Discord friend into a room, as the UI sees it. Rust decides who is listed and sends
 * the pictures; the page never gets a Discord id. */
import type { FriendSeen } from "./friends.ts";
import { iso } from "./notice.ts";

/** A friend the host can invite: has AudioMosh open and is not in this room. */
export interface InvitableFriend extends FriendSeen { inRoom: string | null /* the other room's host name */; invited: boolean }
export interface InviteFriendsView { friends: InvitableFriend[]; full: boolean }
/** An invite a friend's host sent to this lobby. */
export interface FriendInviteView { from: FriendSeen; count: number; cap: number; expiresMs: number }

/** Where a friend who is in another room is. */
export const inRoomLine = (host: string) => `In ${iso(host)}'s room`;

/** The cards that show at `now`: Rust may say nothing when an invite runs out. `moved` when a card
 * came, went or changed place since `shown`, and `waitMs` until the next one runs out. */
export function settleFriendCards(invites: FriendInviteView[], shown: FriendInviteView[], now: number) {
  const cards = invites.filter((i) => i.expiresMs > now);
  const moved = cards.length !== shown.length || cards.some((c, i) => c.from.key !== shown[i].from.key);
  const waitMs = cards.length ? Math.min(...cards.map((c) => c.expiresMs)) - now : null;
  return { cards, moved, waitMs };
}
