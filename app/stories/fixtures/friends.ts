// What Rust sends about Discord friends. Every name is made up, and each picture is a small drawing,
// since the app's CSP lets no remote image in.
import type { FriendSeen, FriendsView } from "../../src/lib/friends";

const picture = (ground: string, mark: string) =>
  `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" fill="${ground}"/><circle cx="32" cy="34" r="18" fill="${mark}"/></svg>`)}`;

const friend = (name: string, handle: string, art: string | null = null): FriendSeen => ({ key: `friend-${name}`, name, handle, picture: art });

const bix = friend("Bix", "bix.wav", picture("#fde68a", "#57534e"));
const cleo = friend("Cleo", "cleopatch", picture("#312e81", "#f472b6"));
const dot = friend("Dot", "dot.dot", picture("#fecdd3", "#8d5a3b"));
const miro = friend("Miro", "miro_ok");
const open = [
  friend("Echo", "echo.fm", picture("#0f172a", "#0ea5e9")),
  friend("Juno", "junebug", picture("#ecfccb", "#15803d")),
  friend("Pax", "pax.pax"),
  friend("Wren", "wrenly", picture("#fde68a", "#c98f62")),
  friend("Fern", "fern.gully", picture("#d9f99d", "#a9714b")),
  friend("Gus", "gusto"),
  friend("Hale", "hale_storm", picture("#1e293b", "#e2e8f0")),
  friend("Ivo", "ivo.ivo", picture("#e2e8f0", "#334155")),
  friend("Kit", "kitkit"),
  friend("Lark", "larkspur", picture("#fed7aa", "#6f4630")),
  friend("Moss", "moss.fm", picture("#ccfbf1", "#0f766e")),
  friend("Nell", "nellie"),
];

/** Four friends in three rooms, and `idle` of the twelve who only have AudioMosh open. Miro's room
 * has a host who is not a friend, and Dot's is full. */
export function friends(idle = 4): FriendsView {
  return {
    kind: "friends",
    rooms: [
      { key: "b1", hostName: "Bix", friends: [bix, cleo], count: 5, cap: 16, canJoin: true, canAsk: false },
      { key: "a7", hostName: null, friends: [miro], count: 2, cap: 8, canJoin: false, canAsk: false },
      { key: "d0", hostName: "Dot", friends: [dot], count: 16, cap: 16, canJoin: false, canAsk: true },
    ],
    open: open.slice(0, idle),
  };
}

/** Bix hosts and lets no friend walk in, so a friend asks. */
export function askRoom(): FriendsView {
  return { kind: "friends", rooms: [{ key: "b1", hostName: "Bix", friends: [bix, cleo], count: 5, cap: 16, canJoin: false, canAsk: true }], open: [] };
}

export function nobodyInARoom(): FriendsView {
  return { kind: "friends", rooms: [], open: [bix, cleo, dot, miro, ...open.slice(0, 4)] };
}
