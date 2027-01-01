// The lobby's friends rail: what Rust sends about the Discord friends who have AudioMosh open, and
// how the rail words and folds it.

/** A friend who answered. `key` is an opaque stable key for lists (never shown). */
export interface FriendSeen {
  key: string;
  name: string;
  /** Empty when the app does not know it. */
  handle: string;
  /** A `data:` URL. */
  picture: string | null;
}

/** A room at least one friend is in. */
export interface FriendRoom {
  /** An opaque key of the room: what lists and Join name it by. */
  key: string;
  /** Null when the host is not a friend who answered. */
  hostName: string | null;
  count: number;
  cap: number;
  /** The host is a friend who answered and says you may walk in. */
  canJoin: boolean;
  /** The host is a friend who answered and does not say walk in: you may ask to be let in. */
  canAsk: boolean;
  friends: FriendSeen[];
}

/** `off`: signed out, or no pass. `open` has AudioMosh open and is in no room. */
export type FriendsView = { kind: "off" } | { kind: "friends"; rooms: FriendRoom[]; open: FriendSeen[] };

/** How many friends in no room the rail shows before it folds the rest into a "+N" chip. */
export const IDLE_SHOWN = 4;

export function fold(open: FriendSeen[], expanded: boolean): { faces: FriendSeen[]; hidden: number; folds: boolean } {
  const folds = open.length > IDLE_SHOWN;
  const faces = folds && !expanded ? open.slice(0, IDLE_SHOWN) : open;
  return { faces, hidden: open.length - faces.length, folds };
}

/** A room's title in parts, so the page can isolate the name's text direction. */
export function roomTitle(room: FriendRoom): { before: string; name: string; after: string } {
  if (room.hostName !== null) return { before: "", name: room.hostName, after: "'s room" };
  return { before: "A room with ", name: room.friends[0].name, after: "" };
}

export function roomLabel(room: FriendRoom): string {
  const t = roomTitle(room);
  return `${t.before}${t.name}${t.after}, ${room.count} of ${room.cap}`;
}

export const isFull = (room: FriendRoom) => room.count >= room.cap;

/** What a room's card offers: Join, Ask to join, that it is full, or that only an invite link gets in. */
export function door(room: FriendRoom): "join" | "ask" | "full" | "link" {
  if (isFull(room)) return "full";
  if (room.canJoin) return "join";
  return room.canAsk ? "ask" : "link";
}

export const moreLabel = (hidden: number) => `Show ${hidden} more ${hidden === 1 ? "friend" : "friends"}`;

/** The letter on the face of a friend with no picture. */
export const initial = (name: string) => (Array.from(name.trim())[0] ?? "?").toUpperCase();

/** Which of the fallback face colors a friend gets. The same key always gets the same one. */
export function tone(key: string, tones: number): number {
  let sum = 0;
  for (const c of key) sum = (sum * 31 + c.codePointAt(0)!) % 65521;
  return sum % tones;
}
