// What the Discord mocks show. Nothing here is a shipped type: the stories draw a design to comment
// on, and no sign-in code exists. Every name is made up.

/** What Discord says a friend is doing. Only the live status opt-in gives it. */
export type Status = "online" | "idle" | "dnd";

export interface Friend {
  name: string;
  /** Their alien, for a friend who uses AudioMosh. A friend who does not has only a Discord picture. */
  alien: number | null;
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
  | { kind: "friends"; rooms: FriendRoom[]; open: Friend[]; onDiscord: Friend[]; live: boolean };

export type Account =
  | { kind: "signedOut" }
  | {
      kind: "signedIn";
      name: string;
      handle: string;
      /** Null when Discord gave the profile and no friends list. */
      friends: { total: number; onAudioMosh: number; live: boolean } | null;
    };

const friend = (name: string, alien: number | null, status: Status = "online", activity: string | null = null): Friend => ({ name, alien, status, activity });

const open = [friend("Echo", 6), friend("Juno", 9, "idle")];
const onDiscord = [friend("Miro", null, "online", "Playing Star Kiln"), friend("Pax", null, "idle", "Watching a stream"), friend("Wren", null, "dnd")];

/** Eight friends: three in two rooms, two with AudioMosh open, three on Discord only. */
export function friends(live: boolean): FriendsView {
  return {
    kind: "friends",
    rooms: [
      { host: "Bix", friends: [friend("Bix", 2), friend("Cleo", 3)], count: 5, cap: 16 },
      { host: "Dot", friends: [friend("Dot", 4, "dnd")], count: 16, cap: 16 },
    ],
    open,
    onDiscord,
    live,
  };
}

/** The same friends on a quiet night: the three from the rooms only have AudioMosh open. */
export function nobodyInARoom(live: boolean): FriendsView {
  return { kind: "friends", rooms: [], open: [friend("Bix", 2), friend("Cleo", 3), friend("Dot", 4, "dnd"), ...open], onDiscord, live };
}
