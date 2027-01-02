// Everything the mock backend answers with. A story starts from `defaultWorld()` and changes what
// it is about.
import type { DiscordAccount } from "../../src/lib/account";
import type { AppEntry, AppInfo, Joined, Resumed } from "../../src/lib/api";
import type { FavoriteView } from "../../src/lib/favorites";
import type { FriendSeen, FriendsView } from "../../src/lib/friends";
import { EMPTY_INBOX, type InboxView } from "../../src/lib/invite";
import { EMPTY_GATE, type GateUi } from "../../src/lib/invites";
import { EMPTY_LIBRARY, type LibraryEntry, type LibraryView } from "../../src/lib/library";
import type { RecentRoom } from "../../src/lib/recent";
import type { SearchHit } from "../../src/lib/search";
import { DEFAULT_SETTINGS, type Settings } from "../../src/lib/settings";
import type { ToolsView } from "../../src/lib/youtube";
import { avatar, look, room } from "./room";

export interface World {
  info: AppInfo;
  settings: Settings;
  /** The room the page finds itself in as it loads, or null for the lobby. */
  room: Resumed | null;
  /** The room Host and Join open. */
  joinRoom: Joined["room"];
  /** What Join does: open the room, or wait for the host to let you in. */
  join: "room" | "knock";
  /** Whether the stage sends sound. */
  sounding: boolean;
  gate: GateUi;
  inbox: InboxView;
  recent: RecentRoom[];
  friends: FriendsView;
  /** The friends whose invites are muted. */
  muted: FriendSeen[];
  favorites: FavoriteView[];
  covers: Record<string, string>;
  library: LibraryView;
  apps: AppEntry[];
  inputs: string[];
  outputs: string[];
  /** What Rust says instead of the apps and the input devices, or null. */
  listsFail: { apps: string; inputs: string } | null;
  tools: ToolsView;
  hits: SearchHit[];
  discord: DiscordAccount;
  /** Discord refused the Join button on the profile. */
  joinRefused: boolean;
  /** The version an update check finds, or null. */
  update: string | null;
  /** The last thing Rust said on an event, told to each new listener. */
  events: Record<string, unknown>;
}

const HOUR = 3_600_000;

export function defaultWorld(): World {
  return {
    info: {
      defaultName: "Ada",
      os: "linux",
      discordShare: false,
      handoff: { apps: { pause: true, mute: true, default: "pause" }, everything: { pause: true, mute: false, default: "pause" } },
      discordPresence: true,
      silencingTest: null,
      silencingLeft: null,
      youtubeBrowsers: [{ id: "firefox", label: "Firefox" }],
    },
    settings: { ...DEFAULT_SETTINGS, name: "Ada", avatar: avatar(1), look: look(1) },
    room: null,
    joinRoom: room(),
    join: "room",
    sounding: true,
    gate: EMPTY_GATE,
    inbox: EMPTY_INBOX,
    recent: [],
    friends: { kind: "off" },
    muted: [],
    favorites: [],
    covers: {},
    library: EMPTY_LIBRARY,
    apps: [
      { name: "Spotify", binary: "spotify", knownPlayer: true },
      { name: "Firefox", binary: "firefox", knownPlayer: false },
      { name: "Some Game", binary: "somegame", knownPlayer: false },
    ],
    inputs: ["USB Microphone", "Line In"],
    outputs: ["Speakers", "Headphones"],
    listsFail: null,
    tools: { ytdlp: true, system: false, supported: true, managed: { ytdlp: "2026.01.01", deno: "2.0.0" }, checkedAt: Date.now() - 2 * HOUR },
    hits: [],
    discord: { kind: "signedOut" },
    joinRefused: false,
    update: null,
    events: {},
  };
}

export function recentRooms(): RecentRoom[] {
  return [
    { room: "room-a", host: "Bix", hostWasMe: false, others: ["Bix", "Cleo"], atMs: Date.now() - 2 * HOUR },
    { room: "room-b", host: "Ada", hostWasMe: true, others: ["Dot"], atMs: Date.now() - 50 * HOUR },
  ];
}

export function favorites(): FavoriteView[] {
  const song = (key: string, title: string, artist: string, host: string | null, days: number): FavoriteView => ({
    key,
    title,
    artist,
    link: host ? { host, id: key } : null,
    atMs: Date.now() - days * 24 * HOUR,
  });
  return [
    song("f1", "Halcyon Drive", "Saltwater Arcade", null, 0),
    song("f2", "Paper Lanterns", "The Velvet Orbit", "example.com", 1),
    song("f3", "Slow Tide", "Marrow & Finch", "example.com", 4),
    song("f4", "Night Bus Home", "Juniper Static", null, 12),
  ];
}

export function library(): LibraryView {
  const entry = (id: number, title: string, artist: string, kind: LibraryEntry["kind"], mb: number): LibraryEntry => ({
    id,
    title,
    artist,
    durationMs: 180_000 + id * 7000,
    bytes: mb * 1024 * 1024,
    addedMs: Date.now() - id * 24 * HOUR,
    playedMs: id % 2 ? Date.now() - id * HOUR : null,
    kind,
    source: kind === "local" ? "File" : "example.com",
    fileName: kind === "local" ? `${title}.flac` : null,
    missing: false,
    linkKey: kind === "download" ? `link-${id}` : null,
  });
  const entries = [
    entry(1, "Paper Lanterns", "The Velvet Orbit", "download", 5),
    entry(2, "Night Bus Home", "Juniper Static", "local", 28),
    entry(3, "Glass Orchard", "The Velvet Orbit", "download", 4),
    entry(4, "Cold Harbor", "Saltwater Arcade", "local", 31),
  ];
  return { entries, totalBytes: 68 * 1024 * 1024, downloadBytes: 9 * 1024 * 1024, canKeep: true, notice: null, generation: 1 };
}
