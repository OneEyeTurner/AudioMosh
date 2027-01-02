// The settings object and the pure rules around it. The Rust side owns the file and checks every
// field (`app/src-tauri/src/settings.rs`). This module has no Svelte or Tauri imports, so
// `node --test` runs `settings.test.ts`.

import type { Intent, Rule, StartMode } from "./api";
import type { Avatar } from "./avatar";
import type { MarkId, OthersMarks } from "./marks";
import type { Saucer } from "./saucer.ts";
import type { BarStyle } from "./bars";
import type { BufferChoice } from "./network";
import { preset, type PresetId } from "./turns.ts";
import type { Visual } from "./visuals.ts";
import { DEFAULT_TEMPERAMENT, DEFAULT_TINT, type Temperament, type Tint } from "./feelings.ts";

export type Theme = "system" | "light" | "dark";
export type Accent = "violet" | "blue" | "teal" | "rose";
export type Motion = "system" | "reduce" | "full";
export type TextSize = "normal" | "large";
/** Which builds the updater follows: published releases, or the dev builds of `main`. */
export type UpdateChannel = "stable" | "dev";
export type BrowserId = string;
/** How often your alien speaks on its own. `off` also hides the other aliens' quips and answers. */
export type Chatter = "off" | "rare" | "lively";
/** Whether a round robin slot is one song or a stretch of `turnSec`. */
export type RrSlot = "song" | "time";

/** A look kept under a name: 1 to 24 characters, and the 19 bytes. */
/** `saucerLook` is the 13 saucer bytes the slot was saved with, null for a slot saved with the saucer drawn from the
 * alien, and absent for one saved before the saucer look, which says nothing of the saucer. */
export interface SavedLook { name: string; look: number[]; saucerLook?: number[] | null }
export const SAVED_LOOK_COUNT = 3;
export type SavedLooks = [SavedLook | null, SavedLook | null, SavedLook | null];

/** Which look the stage card shows: `bars`, drawn in the style `stageBars` names, or a canvas visual. */
export type StageVisual = "bars" | Visual;

/** As `get_settings` returns it. The Rust `Settings` struct, in camelCase. */
export interface Settings {
  /** The name the lobby offers. Empty until chosen. */
  name: string;
  /** Null plays to the system default. */
  output: string | null;
  /** The volume each stream off stage starts at, in percent. The app hears only the stage. */
  volume: number;
  hostMode: StartMode;
  /** The length of a time slot. */
  turnSec: number;
  /** The sequence a round robin room you host starts with. */
  rrPreset: PresetId;
  /** The preset's count of slots a block plays, 1 to 9. */
  rrEach: number;
  rrSlot: RrSlot;
  /** "A long song ends after", in minutes: one of `LONG_SONG_MINUTES`. */
  rrLongSongMin: number;
  /** With time slots: cut the song when the time is up. */
  rrCut: boolean;
  rememberShare: boolean;
  lastApps: string[];
  theme: Theme;
  accent: Accent;
  /** Album art: the accent follows the cover of the song on stage, and shows violet while the
   * stage has none. On by default. `accent` keeps the color older builds show. */
  albumAccent: boolean;
  /** "Background reacts to the music": with Album art on, a glow rises in the backdrop with the
   * stage's bass. On by default. */
  backgroundReacts: boolean;
  motion: Motion;
  textSize: TextSize;
  /** How the stage card draws its bars on this device, when `stageVisual` is `bars`. */
  stageBars: BarStyle;
  /** The look of the stage card on this device: the bars in `stageBars`, or a canvas visual. A
   * field of its own, because older builds reset a `stageBars` they do not know. Halo + Ribbons
   * by default. `visuals.ts` joins the two into one look. */
  stageVisual: StageVisual;
  /** Show AudioMosh on my Discord profile. Off by default. */
  discordPresence: boolean;
  /** Put a Join button on my profile. It holds your own choice only while `discordJoinSet`;
   * `joinButton` says what applies. */
  discordJoin: boolean;
  /** You ticked or unticked the Join button box yourself. */
  discordJoinSet: boolean;
  /** Members can put Join on their profiles too, while I host. On by default. `joinMembers` says
   * when it applies. */
  discordJoinMembers: boolean;
  /** "Members' friends can ask to join": while I host, my members can invite their Discord
   * friends, who knock. On by default. */
  memberInvites: boolean;
  /** A Discord friend joins the room without a knock while it has space. On by default. */
  friendsWalkIn: boolean;
  /** "List this device for Discord friends": while signed in, AudioMosh's sign-in service keeps this
   * device's key so Discord friends can find it. On by default. */
  friendsFindMe: boolean;
  /** The alien the room shows beside your name. A first run draws one at random. */
  avatar: Avatar;
  /** The saucer your alien flies. Null flies the one drawn from your alien (`fromAlien`), the same on every screen. */
  saucer: Saucer | null;
  /** The saucer with every part: 13 bytes (`saucer.ts`), over `saucer`. Null when `saucer` is null. A build that does not send it leaves this absent, which reads as `saucer` alone. */
  saucerLook: number[] | null;
  /** The mark your alien wears while you are on stage. The ring by default. */
  stageMark: MarkId;
  /** Appearance's "On-stage marks": each member's pick, or the ring for everyone but you. */
  othersMarks: OthersMarks;
  /** The alien's look: 19 bytes, one per slot (`look.ts`). `avatar` keeps the nearest 0.4.0 alien
   * to it, so an older build still shows a valid one. */
  look: number[];
  /** Three places to keep a look and wear it in one click. */
  savedLooks: SavedLooks;
  /** "Get dev builds (from main)" in Settings, About, Updates. Stable by default. */
  updateChannel: UpdateChannel;
  /** "Save every download to my library": songs downloaded from links stay in the library after
   * they play. Off by default. */
  keepDownloads: boolean;
  /** The size kept downloads may take before the library warns, in GB: 1, 2, 5 or 10. Null
   * never warns. */
  libraryCapGb: number | null;
  /** Rare by default. */
  chatter: Chatter;
  /** How your alien behaves: five steps, 0 to 4. The middle step of each is what the app did before temperaments. The backend writes `chatter` from `temperament.chatty`. */
  temperament: Temperament;
  /** The finish and color around your bubbles. None, in your alien's color, by default. */
  bubbleTint: Tint;
  /** Show typed words, quips and answers in bubbles. Reactions show either way. On by default. */
  bubbles: boolean;
  /** Let everyone in the room press Next, Previous and Play/Pause on the players I share while
   * they are on stage. The host and I always may. Off by default. */
  roomControl: boolean;
  /** A room on macOS reminds me that a Discord screen share with audio would also broadcast
   * AudioMosh's playback, since AudioMosh cannot tell there whether one is live. Closing the
   * reminder turns this off. On by default. */
  discordShareReminder: boolean;
  /** "Show the room when I'm in a menu": while Settings, the Library, Favorites, the Share sheet,
   * Invite links, the Sequencer or Temperament cover my room, friends see my alien work at the control that opens
   * it. Which menu, never what is in it. On by default. */
  menuPresence: boolean;
  /** My laser's type and impact mark, by their byte in `LASER_TYPES` and `LASER_IMPACTS`. A byte
   * past the list reads as the first. Bolt and Soot by default. */
  laserType: number;
  laserImpact: number;
  /** My level for the stage, in every mode, 0 to 200 percent, on this device only. 100 on a new install. */
  stageLevel: number;
  /** "Park the aliens": no saucer leaves its place. On this device only, never sent to the room.
   * Off by default. */
  parkAliens: boolean;
  /** "Keep aliens off the controls": saucers fly behind buttons and text. On this device only,
   * never sent to the room. On by default. */
  aliensOffControls: boolean;
  /** "Hide automated messages": the chat history lists only typed words and reactions a member
   * sent, and hides quips and replies. On this device only, never sent to the room. Off by
   * default. */
  chatHandOnly: boolean;
  youtubeSignIn: boolean;
  youtubeBrowser: BrowserId;
  /** "Hear it with the room". Off by default. These three are on this device only, never sent to
   * the room. */
  hearWithRoom: boolean;
  /** How far I move what I hear of the stage, in ms: -100 to 400 in steps of 10. */
  nudgeMs: number;
  buffer: BufferChoice;
}

export const DEFAULT_SETTINGS: Settings = {
  name: "",
  output: null,
  volume: 100,
  hostMode: "open",
  turnSec: 60,
  rrPreset: "inTurn",
  rrEach: 1,
  rrSlot: "song",
  rrLongSongMin: 10,
  rrCut: false,
  rememberShare: true,
  lastApps: [],
  theme: "system",
  accent: "violet",
  albumAccent: true,
  backgroundReacts: true,
  motion: "system",
  textSize: "normal",
  stageBars: "bars",
  stageVisual: "haloRibbons",
  discordPresence: false,
  discordJoin: false,
  discordJoinSet: false,
  discordJoinMembers: true,
  memberInvites: true,
  friendsWalkIn: true,
  friendsFindMe: true,
  // The Rust side always sends a saved avatar; this stands in only until settings load. It is
  // `DEFAULT_AVATAR`, which `settings.test.ts` checks.
  avatar: { head: "round", eyes: "two", look: "googly", mouth: "smile", top: "antennae", extra: "plain", skin: "lime", backdrop: "night" },
  saucer: null,
  saucerLook: null,
  stageMark: "ring",
  othersMarks: "theirs",
  // `fromOld(DEFAULT_AVATAR)` as bytes, which `settings.test.ts` checks.
  look: [0, 1, 1, 0, 1, 0, 0, 0, 0, 0, 0, 200, 200, 200, 200, 200, 200, 200, 200],
  savedLooks: [null, null, null],
  updateChannel: "stable",
  keepDownloads: false,
  libraryCapGb: null,
  chatter: "rare",
  temperament: DEFAULT_TEMPERAMENT,
  bubbleTint: DEFAULT_TINT,
  bubbles: true,
  roomControl: false,
  discordShareReminder: true,
  menuPresence: true,
  laserType: 0,
  laserImpact: 0,
  stageLevel: 100,
  parkAliens: false,
  aliensOffControls: true,
  chatHandOnly: false,
  youtubeSignIn: false,
  youtubeBrowser: "firefox",
  hearWithRoom: false,
  nudgeMs: 0,
  buffer: "balanced",
};

/** Whether the profile gets the Join button: your own choice if you made one, else on while you
 * are signed in with Discord, and never with presence off. `Settings::join_button` in
 * `settings.rs` is the same rule. */
export function joinButton(
  s: Pick<Settings, "discordPresence" | "discordJoin" | "discordJoinSet">,
  signedIn: boolean,
): boolean {
  return s.discordPresence && (s.discordJoinSet ? s.discordJoin : signedIn);
}

/** Whether a host shares its join code with its members: while signed in with Discord, with its
 * own Join on. `Settings::join_members` in `settings.rs` is the same rule. */
export function joinMembers(
  s: Pick<Settings, "discordPresence" | "discordJoin" | "discordJoinSet" | "discordJoinMembers">,
  signedIn: boolean,
): boolean {
  return s.discordJoinMembers && signedIn && joinButton(s, signedIn);
}

export const MAX_VOLUME = 200;
/** `MIN_TURN_MS` and `MAX_TURN_MS` in `mosh-core`, in seconds. */
export const MIN_TURN_SEC = 10;
export const MAX_TURN_SEC = 3600;
export const MIN_EACH = 1;
export const LONG_SONG_MINUTES = [5, 8, 10, 15, 20, 30];
export const MAX_NAME_CHARS = 32;
export const NAME_RULE = `Use up to ${MAX_NAME_CHARS} characters, with no control or text direction characters.`;
export const TURN_RULE = `Turn length is ${MIN_TURN_SEC} to ${MAX_TURN_SEC} seconds.`;

/** What `valid_name` refuses: control characters, line and paragraph separators, bidi
 * embeddings, overrides and isolates, interlinear annotations, and direction marks. */
const BAD_NAME_CHAR = /[\p{Cc}\u061c\u200e\u200f\u2028\u2029\u202a-\u202e\u2066-\u2069\ufff9-\ufffb]/u;

/** A quick check before the Rust side has the last word: 1 to `max` characters, none of them
 * control or text direction characters, and something visible (`valid_name` refuses a name of
 * only Default_Ignorable_Code_Point characters and spaces). */
export function plausibleText(text: string, max: number): boolean {
  const n = text.trim();
  return (
    n.length > 0 &&
    [...n].length <= max &&
    !BAD_NAME_CHAR.test(n) &&
    n.replace(/\p{Default_Ignorable_Code_Point}/gu, "").trim().length > 0
  );
}

/** `plausibleText` for a member's name. */
export const plausibleName = (name: string): boolean => plausibleText(name, MAX_NAME_CHARS);

/** The Accent color group's choices: Album art, then the four colors. */
export type AccentChoice = "album" | Accent;

/** The choice the Accent color group shows as picked. */
export function accentChoice(s: Settings): AccentChoice {
  return s.albumAccent ? "album" : s.accent;
}

/** What picking `c` saves. Album art leaves `accent` alone, so an older build still shows the
 * color chosen last. */
export function accentPatch(c: AccentChoice): Partial<Settings> {
  return c === "album" ? { albumAccent: true } : { albumAccent: false, accent: c };
}

/** What localStorage kept before settings had a file. */
export interface Remembered {
  name: string | null;
  output: string | null;
}

/** The fields to move from `old` into `s`: only into fields still at their default, and only
 * values that could pass. Null when there is nothing to move. */
export function migrate(s: Settings, old: Remembered): Partial<Settings> | null {
  const patch: Partial<Settings> = {};
  if (!s.name && old.name && plausibleName(old.name)) patch.name = old.name.trim();
  if (s.output === null && old.output) patch.output = old.output;
  return Object.keys(patch).length ? patch : null;
}

/** The rule a round robin room you host starts with: the preset follows the room, so it names no
 * blocks. Shuffle is In turn with its switch on. */
export function hostRule(s: Settings): Rule {
  const { follows, shuffle } = preset(s.rrPreset);
  return {
    blocks: [],
    follows,
    each: s.rrEach,
    shuffle,
    slot: s.rrSlot === "time" ? { kind: "time", ms: s.turnSec * 1000, cut: s.rrCut } : { kind: "song" },
    longSongMs: s.rrLongSongMin * 60_000,
  };
}

/** The intent that puts a room you just hosted in your default mode. A new room is open, so
 * open needs none. */
export function hostIntent(s: Settings): Intent | null {
  switch (s.hostMode) {
    case "open":
      return null;
    case "roundRobin":
      return { kind: "setTurns", rule: hostRule(s) };
    default:
      return { kind: "setMode", mode: s.hostMode };
  }
}

/** A typed turn length, or null when it is not a whole number of seconds in range. */
export function turnSec(value: number | null): number | null {
  if (value === null || !Number.isInteger(value) || value < MIN_TURN_SEC || value > MAX_TURN_SEC) return null;
  return value;
}
