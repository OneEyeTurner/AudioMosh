// What the Discord mocks show. Nothing here is a shipped type: the stories draw a design to comment
// on, and no sign-in code exists. Every name is made up.
import type { Pictured } from "./pictures";

/** What Discord says a friend is doing. Only the live status opt-in gives it. */
export type Status = "online" | "idle" | "dnd";
export const STATUS: Record<Status, string> = { online: "Online", idle: "Idle", dnd: "Do not disturb" };

/** A Discord friend who has AudioMosh open. Nobody else is listed. */
export interface Friend {
  name: Pictured;
  /** Their name on Discord. */
  handle: string;
  alien: number;
  status: Status;
  activity: string | null;
}

export interface FriendRoom {
  host: string;
  /** The friends in it. The room may hold others too. */
  friends: Friend[];
  count: number;
  cap: number;
}

export type FriendsView =
  | { kind: "signedOut" }
  /** `open` has AudioMosh open and is in no room. */
  | { kind: "friends"; rooms: FriendRoom[]; open: Friend[]; live: boolean };

export type Account =
  | { kind: "signedOut" }
  | {
      kind: "signedIn";
      name: Pictured;
      handle: string;
      /** Null when Discord gave the profile and no friends list. */
      friends: { total: number; onAudioMosh: number; live: boolean } | null;
    };

const friend = (name: Pictured, handle: string, alien: number, status: Status = "online", activity: string | null = null): Friend => ({ name, handle, alien, status, activity });

const bix = friend("Bix", "bix.wav", 2);
const cleo = friend("Cleo", "cleopatch", 3, "idle");
const dot = friend("Dot", "dot.dot", 4, "dnd");
const miro = friend("Miro", "miro_ok", 7);
const open = [friend("Echo", "echo.fm", 6, "online", "Playing Star Kiln"), friend("Juno", "junebug", 9, "idle"), friend("Pax", "pax.pax", 11, "dnd", "Watching a stream"), friend("Wren", "wrenly", 12)];
const more = [
  friend("Fern", "fern.gully", 13, "online", "Listening to Spotify"),
  friend("Gus", "gusto", 14, "idle"),
  friend("Hale", "hale_storm", 15),
  friend("Ivo", "ivo.ivo", 16, "dnd"),
  friend("Kit", "kitkit", 17, "online", "Playing Moth Garden"),
  friend("Lark", "larkspur", 18),
  friend("Moss", "moss.fm", 19, "idle"),
  friend("Nell", "nellie", 20, "online", "Watching a stream"),
];

/** Four friends in three rooms, and `idle` of the twelve who only have AudioMosh open. */
export function friends(live: boolean, idle = open.length): FriendsView {
  return {
    kind: "friends",
    rooms: [
      { host: "Bix", friends: [bix, cleo], count: 5, cap: 16 },
      { host: "Miro", friends: [miro], count: 2, cap: 8 },
      { host: "Dot", friends: [dot], count: 16, cap: 16 },
    ],
    open: [...open, ...more].slice(0, idle),
    live,
  };
}

/** The same friends on a quiet night: all eight only have AudioMosh open. */
export function nobodyInARoom(live: boolean): FriendsView {
  return { kind: "friends", rooms: [], open: [bix, cleo, dot, miro, ...open], live };
}

/** A friend the host of a room can invite. */
export interface Invitable extends Friend {
  /** The room they are in now, if any. */
  inRoom: string | null;
  invited: boolean;
}

export interface InviteView {
  friends: Invitable[];
  /** The room has no space left. */
  full: boolean;
}

/** Ada hosts Bix, Cleo and Dot. The friends left to invite, `invited` of them already. */
export function invitable(invited: Pictured[] = [], full = false): InviteView {
  const row = (f: Friend, inRoom: string | null = null): Invitable => ({ ...f, inRoom, invited: invited.includes(f.name) });
  return { friends: [...open.map((f) => row(f)), row(miro, "Miro's room")], full };
}
