import { invoke } from "@tauri-apps/api/core";
import type { Settings } from "./settings";
import type { Avatar } from "./avatar";
import type { BubbleView, ReactionName } from "./bubbles";
import type { ToolsView, UpdateView } from "./youtube";
import { listen } from "@tauri-apps/api/event";
import type { InboxView, LinkEvent } from "./invite";
import type { CopiedUi, GateUi, LinkSettings } from "./invites";
import type { RecentRoom } from "./recent";
import type { FavoriteView } from "./favorites";
import type { Loved } from "./notice";
import type { MediaKey, PressedEvent } from "./presses";
import type { LibraryView } from "./library";

export type SourceKind = "apps" | "system" | "device" | "file";
export type ModeKind = "open" | "elected" | "roundRobin" | "queue";

export interface SourceView { id: number; label: string; kind: SourceKind }
export interface KeyView { member: number; source: number }
export interface MemberView { idx: number; name: string; peerShort: string; sources: SourceView[]; vote: KeyView | null; away: boolean; avatar: Avatar; lovesCurrent: boolean }
export type ModeView =
  | { kind: "open" }
  | { kind: "elected" }
  | { kind: "roundRobin"; turnMs: number }
  | { kind: "queue" };
/** Whether a queue entry plays again: `more` plays after this one (1 to 9), or until turned off. */
export type Repeat = { kind: "off" } | { kind: "times"; more: number } | { kind: "loop" };
/** How a queued track sounds: speed in percent (pitch moves with it), bass boost in dB, reverb mix in percent. */
/** `pitch` is null when it moves with the speed, else semitones set apart from it. */
export interface Effects { speed: number; pitch: number | null; bassDb: number; reverb: number }
export interface QueueView { id: number; owner: number; title: string; durationMs: number | null; repeat: Repeat; effects: Effects;
  /** The link id of my own download, shared with `LibraryEntry.linkKey` once the library holds it. Null for any other entry. */
  keepKey: string | null }
/** The controls the stage bar may draw. The engine derives them from the room rules. `next`,
 * `previous` and `playPause` press the keys of a live share's player: set only when it offers
 * them and this member may press them. `seek` moves the track on stage: only its owner's. */
export interface StageCan { skip: boolean; volume: boolean; repeat: boolean; effects: boolean; seek: boolean; next: boolean; previous: boolean; playPause: boolean }
export interface NowPlayingView {
  key: KeyView;
  kind: "live" | "queued";
  role: "owner" | "host" | "guest";
  /** The queued entry's full title, else the source label. */
  title: string;
  sourceKind: SourceKind;
  entry: number | null;
  /** Which play of the entry this is: a repeat starts the elapsed time again. */
  play: number;
  durationMs: number | null;
  repeat: Repeat;
  /** None of them for a live share. */
  effects: Effects;
  can: StageCan;
}
/** What happened to one slot of a round robin turn. */
export type Mark = "ended" | "skipped" | "absent" | "paused" | "cut" | "limit" | "passed" | "stopped" | "dropped" | "left";
/** One member's tile in the sequence: `slots` is 1 to 9. */
export interface Block { member: number; slots: number }
export type SlotView = { kind: "song" } | { kind: "time"; ms: number; cut: boolean };
/** How the room plays its turns. `follows` is set while a preset fills `blocks` from the room. */
export interface Rule { blocks: Block[]; follows: "inTurn" | "snake" | null; each: number; shuffle: boolean; slot: SlotView; longSongMs: number }
/** `member` is null once its member left. */
export interface Played { member: number | null; slots: number; marks: Mark[] }
/** Round robin's turns, set exactly while the room plays them (a host on `audiomosh/21`). */
export interface TurnsView {
  /** The rule this round plays. */
  rule: Rule;
  /** A saved change, which plays from the next round: the chip shows `next ?? rule`. */
  next: Rule | null;
  round: number;
  /** This round in play order. */
  now: Played[];
  /** The block on stage, or about to be. */
  at: number;
  /** Up to 3 rounds before this one, oldest first. */
  past: Played[][];
  /** The room's members in join order: `order[0]` is "A", `order[1]` "B". */
  order: number[];
  onStage: number | null;
  /** The stream the next member plays, as the host's reducer picks it: their queue while it has
   * songs, else their lowest live share. Null when nobody is next. */
  nextKey: KeyView | null;
  /** Slots of the block on stage that have a mark: "song 2 of 3" is `marked + 1` of its slots. */
  marked: number;
  slotsLeft: number;
  /** `idle`: nobody in the sequence is ready. `finishing`: time slots, the time is up and the
   * song that plays finishes. */
  phase: "idle" | "playing" | "finishing";
  /** Time slots: the turn's whole time, slots times the slot length, for the time bar. Null for
   * song slots. */
  turnTimeMs: number | null;
  /** Time slots: the deadline less now, as the view left Rust. The host reads its own clock and a
   * guest the clock the turns landed on, so count down from the moment the view arrived. */
  timeLeftMs: number | null;
}
export interface RoomView {
  me: number;
  host: number;
  /** Who takes over when the host leaves, if anyone can. */
  nextHost: number | null;
  /** The member the host picked to take over. */
  heir: number | null;
  /** Snapshots order by (term, epoch): a new host's epoch can be lower than its last host's. */
  term: number;
  epoch: number;
  mode: ModeView;
  stage: KeyView | null;
  members: MemberView[];
  queue: QueueView[];
  nowPlaying: NowPlayingView | null;
  /** The link id of my own queued download on stage, never the link. */
  stageLink: string | null;
  /** Null for any mode but round robin, and for a round robin a 0.4.0 host runs. */
  turns: TurnsView | null;
}

/** "When someone else takes the stage", for one share. */
export type HandoffPolicy = "pause" | "mute" | "off";
/** What AudioMosh paused or muted for a share, and still has to undo. */
export type Held = "nothing" | "paused" | "muted";
export interface HandoffSupport { pause: boolean; mute: boolean; default: HandoffPolicy }
export interface HandoffView { source: number; policy: HandoffPolicy; held: Held }

/** What a share in the room plays. Peer text: draw it isolated. `art` is a `data:` URL of a
 * JPEG this app decoded and encoded again, never a URL a peer sent. `paused`: the sharer's player
 * holds the song paused, so the room shows it dimmed and marked Paused. */
export interface SongView { member: number; source: number; title: string; artist: string; art: string | null; paused: boolean }
/** "Show what's playing" on one of this member's shares. */
export interface ShowView { source: number; show: boolean }
/** How far one share has played as the event left Rust, in heard time: at its speed. */
export interface ProgressView { member: number; source: number; atMs: number; lengthMs: number; paused: boolean }

export interface AppInfo {
  defaultName: string;
  os: string;
  discordShare: boolean;
  handoff: { apps: HandoffSupport; everything: HandoffSupport };
  /** This build can show AudioMosh on a Discord profile: it has a Discord application id. */
  discordPresence: boolean;
}
/** `knownPlayer`: a music player, whose share shows its song by default. */
export interface AppEntry { name: string; binary: string | null; knownPlayer: boolean }
export interface Joined { room: RoomView }
export interface Resumed extends Joined {
  listen: ListenMode;
  volumes: { member: number; source: number; gain: number }[];
  handoff: HandoffView[];
  playing: SongView[];
  showPlaying: ShowView[];
  progress: ProgressView[];
}

export interface AppPick { name: string; binary: string | null }

export type ShareSpec =
  | { kind: "apps"; apps: AppPick[] }
  | { kind: "everything" }
  | { kind: "device"; device: string | null }
  | { kind: "tone"; hz: number };

export type ListenMode = { kind: "stage" } | { kind: "solo"; member: number; source: number } | { kind: "mix" };

export type Intent =
  /** Round robin is entered through `setTurns`. */
  | { kind: "setMode"; mode: Exclude<ModeKind, "roundRobin"> }
  /** Host only: round robin plays `rule`, from the next round when it already does. */
  | { kind: "setTurns"; rule: Rule }
  /** The member on turn, or the host, ends the turn. */
  | { kind: "passTurn" }
  | { kind: "takeStage"; member: number; source: number }
  | { kind: "vote"; key: KeyView | null }
  | { kind: "skip"; id: number }
  | { kind: "removeQueued"; id: number }
  | { kind: "setRepeat"; id: number; repeat: Repeat }
  | { kind: "setEffects"; id: number; effects: Effects }
  | { kind: "setHeir"; member: number | null };

export interface StreamStats {
  member: number; source: number; received: number; lost: number; late: number; underruns: number; errorMs: number;
}
export interface Drops { malformed: number; unpublished: number; rateLimited: number; sendFailed: number; localFull: number; intentsRateLimited: number; bubblesHushed: number }
export interface Stats { packetsSent: number; packetsReceived: number; underruns: number; streams: StreamStats[]; drops: Drops }

export interface EndedEvent { reason: "kicked" | "ended" | "disconnected"; detail: string }
export interface ShareStoppedEvent { source: number; reason: string }
/** `to` hosts the room now. `from` hosted before, or is null when this member did and stepped
 * down. `lost` is set when the old host vanished. No invite comes with it: the new host copies
 * one. */
export interface HostChangedEvent { from: string | null; to: string; toMe: boolean; lost: boolean }
export interface HandoffEvent { source: number; held: Held }

/** Tauri rejects with a bare string; callers always get an Error. */
async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw e instanceof Error ? e : new Error(String(e));
  }
}

/** A join that failed. `knockAgain`: the host let the knock time out, so the lobby offers to
 * knock again. */
export class JoinError extends Error {
  knockAgain: boolean;
  constructor(message: string, knockAgain: boolean) {
    super(message);
    this.knockAgain = knockAgain;
  }
}

/** The join commands reject with `{ message, knockAgain }`. */
async function callJoin(cmd: string, args: Record<string, unknown>): Promise<Joined> {
  try {
    return await invoke<Joined>(cmd, args);
  } catch (e) {
    if (e && typeof e === "object" && "message" in e) {
      const f = e as { message: unknown; knockAgain?: unknown };
      throw new JoinError(String(f.message), f.knockAgain === true);
    }
    throw e instanceof Error ? e : new Error(String(e));
  }
}

export const appInfo = () => call<AppInfo>("app_info");
export const discordShare = () => call<boolean>("discord_share");
export const listApps = () => call<AppEntry[]>("list_apps");
export const listInputDevices = () => call<string[]>("list_input_devices");
export const listOutputDevices = () => call<string[]>("list_output_devices");
export const currentRoom = () => call<Resumed | null>("current_room");
export const hostRoom = (name: string, output: string | null) => call<Joined>("host_room", { name, output });
export const joinRoom = (ticket: string, name: string, output: string | null) =>
  callJoin("join_room", { ticket, name, output });
/** Joins with the invite a link brought. `id` must still name the pending invite. */
export const joinInvite = (id: number, name: string, output: string | null) =>
  callJoin("join_invite", { id, name, output });
/** Stops the join that is connecting or knocking. */
export const cancelJoin = () => call<void>("cancel_join");
/** Comes back to a recent room on this device's key. A room that cannot take it back leaves the
 * list. */
export const rejoinRoom = (room: string, name: string, output: string | null) =>
  callJoin("rejoin_room", { room, name, output });
export const recentRooms = () => call<RecentRoom[]>("recent_rooms");
/** The room an update left to rejoin, once. */
export const takeResume = () => call<RecentRoom | null>("take_resume");
/** `on`: leave the room for the app the update starts to rejoin. Off: the install failed. */
export const prepareRestart = (on: boolean) => call<void>("prepare_restart", { on });
/** The host's invites. Rust puts the link on the clipboard and returns only what the toast says. */
export const copyInvite = (settings: LinkSettings, fresh: boolean, discord: boolean) =>
  call<CopiedUi>("copy_invite", { settings, fresh, discord });
export const copyInviteAgain = (id: number, discord: boolean) => call<CopiedUi>("copy_invite_again", { id, discord });
export const revokeInvite = (id: number) => call<void>("revoke_invite", { id });
export const revokeAllInvites = () => call<void>("revoke_all_invites");
export const setInviteApproval = (id: number, approval: boolean) => call<void>("set_invite_approval", { id, approval });
export const admitKnock = (id: number) => call<void>("admit_knock", { id });
export const denyKnock = (id: number) => call<void>("deny_knock", { id });
export const forgetKnown = () => call<void>("forget_known");
export const inviteGate = () => call<GateUi>("invite_gate");
export const pendingInvite = () => call<InboxView>("pending_invite");
/** Keeps the invite `id` names when a second link asked which one to use. */
export const chooseInvite = (id: number) => call<InboxView>("choose_invite", { id });
export const forgetInvite = () => call<void>("forget_invite");
/** Leaves a marker so the relaunched app ignores the link in the arguments it repeats. */
export const beforeRelaunch = (on: boolean) => call<void>("before_relaunch", { on });
/** A host hands the room on unless `endForEveryone` is set. */
export const leaveRoom = (endForEveryone = false) => call<void>("leave_room", { endForEveryone });
/** `handoff` and `showPlaying` apply to app shares and "Everything" only. `null` picks the
 * default. */
export const share = (spec: ShareSpec, label: string, handoff: HandoffPolicy | null, showPlaying: boolean | null) =>
  call<number>("share", { spec, label, handoff, showPlaying });
/** Turns "Show what's playing" on or off for a live share. Off clears the song at once. */
export const setShowPlaying = (source: number, show: boolean) => call<void>("set_show_playing", { source, show });
/** Moves my track on stage to `atMs` of heard time. Everyone hears it from there. */
export const seekQueue = (atMs: number) => call<void>("seek_queue", { atMs });
export const setHandoff = (source: number, policy: HandoffPolicy) => call<void>("set_handoff", { source, policy });
/** The page shows the stage bars, or stops. Levels come as `stage://levels` only while it does. */
export const setStageLevels = (on: boolean) => call<void>("set_stage_levels", { on });
/** The stage's band levels, 0 to 255 each, bass first, about 30 times a second while the stage
 * sounds, then one frame of zeros when it falls silent. */
export const onStageLevels = (f: (levels: number[]) => void) => listen<number[]>("stage://levels", (e) => f(e.payload));
export const stopShare = (source: number) => call<void>("stop_share", { source });
export const setListen = (listenMode: ListenMode) => call<void>("set_listen", { listen: listenMode });
export const setVolume = (member: number, source: number, gain: number) =>
  call<void>("set_volume", { member, source, gain });
export const setOutput = (device: string | null) => call<void>("set_output", { device });
export const roomIntent = (intent: Intent) => call<void>("room_intent", { intent });
/** Presses a media key on the live share on stage. The answer comes as `room://pressed`. */
export const pressKey = (key: KeyView, action: MediaKey) => call<void>("press", { key, action });
export const kick = (member: number) => call<void>("kick", { member });
export const stats = () => call<Stats>("stats");
/** One readable line per file that did not queue. An empty list means all did. */
export const enqueueFiles = (paths: string[]) => call<string[]>("enqueue_files", { paths });
/** Downloads a pasted link on this machine and queues it. Resolves to the queued title. */
export const enqueueUrl = (url: string) => call<string>("enqueue_url", { url });
export const cancelUrl = () => call<void>("cancel_url");
/** Whether links to web pages work. The queue panel asks, which also lets a due update check of
 * AudioMosh's yt-dlp and Deno start. */
export const urlSupport = () => call<ToolsView>("url_support");
/** The same, for Settings, without starting a check. */
export const toolsStatus = () => call<ToolsView>("tools_status");
/** Downloads, checks and installs yt-dlp and Deno, with `tools://progress` events. Resolves to
 * null when `cancelTools` stopped it. */
export const installTools = () => call<ToolsView | null>("install_tools");
export const cancelTools = () => call<void>("cancel_tools");
export const updateTools = () => call<UpdateView>("update_tools");
export const removeTools = () => call<ToolsView>("remove_tools");

/** What `library_add_files` returns: one readable line per file that was not added. */
export interface LibraryAdded { failed: string[]; library: LibraryView }
/** The library, newest first, with sizes read from disk now. */
export const libraryList = () => call<LibraryView>("library_list");
/** Adds files the user picked or dropped. Rust checks each path; it never copies a file. */
export const libraryAddFiles = (paths: string[]) => call<LibraryAdded>("library_add_files", { paths });
/** Forgets entries. A saved download's file goes, once the queue lets go of it. */
export const libraryRemove = (ids: number[]) => call<LibraryView>("library_remove", { ids });
/** Queues entries in this room, like files. One readable line per entry that did not queue. */
export const libraryQueue = (ids: number[]) => call<string[]>("library_queue", { ids });

/** Returns the new list. */
export const keepQueued = (entry: number) => call<LibraryView>("keep_queued", { entry });

/** A link download in progress. `title` is the site's, once yt-dlp has named it. */
export interface FetchProgress { title: string | null; bytes: number }

export interface SettingsView { settings: Settings; notice: string | null }
export interface FavoritesView { favorites: FavoriteView[]; notice: string | null }
/** Favorites stay on this machine, in `favorites.json`. */
export const favorites = () => call<FavoritesView>("favorites");
/** Favorites the song the stage card shows. `entry` names a queued track, so Rust can keep the
 * link of a download this machine queued. Resolves to the whole list, the newest first. */
export const addFavorite = (song: { title: string; artist: string; entry: number | null }) =>
  call<FavoriteView[]>("add_favorite", { song });
export const removeFavorites = (keys: string[]) => call<FavoriteView[]>("remove_favorites", { keys });
/** Tells the room whether the song on stage is one of my favorites: the song, or null. */
export const setLovesCurrent = (song: { title: string; artist: string; entry: number | null } | null) =>
  call<void>("set_loves_current", { song });
export const getSettings = () => call<SettingsView>("get_settings");
export const saveSettings = (settings: Settings) => call<Settings>("set_settings", { settings });
export const resetSettings = () => call<Settings>("reset_settings");
/** Opens a page in the browser. The app knows the URLs: `releases` is this channel's. */
export const openPage = (page: "releases" | "repo") => call<void>("open_page", { page });
/** Has this member's alien say `text`. The host shows it unless this member typed less than 5 s
 * ago. */
export const say = (text: string) => call<void>("say", { text });
/** Pops `reaction` over this member's alien. */
export const react = (reaction: ReactionName) => call<void>("react", { reaction });

export interface RoomEvents {
  state(view: RoomView): void;
  ended(e: EndedEvent): void;
  rejected(message: string): void;
  hostChanged(e: HostChangedEvent): void;
  /** True while this member looks for the room after losing its host. */
  reconnecting(on: boolean): void;
  shareStopped(e: ShareStoppedEvent): void;
  handoff(e: HandoffEvent): void;
  /** Every song the room shows, each time one changes. */
  playing(songs: SongView[]): void;
  /** How far every share has played, each time one changes. */
  progress(all: ProgressView[]): void;
  fetchProgress(p: FetchProgress): void;
  link(e: LinkEvent): void;
  gate(g: GateUi): void;
  knocking(device: string): void;
  /** Another member favorited my song on stage. */
  loved(e: Loved): void;
  /** The answer to a media key this window pressed. */
  pressed(e: PressedEvent): void;
  /** A bubble or a reaction the room showed, as this member's settings let it show. */
  bubble(v: BubbleView): void;
}

export async function subscribe(h: RoomEvents): Promise<() => void> {
  const offs = await Promise.all([
    listen<RoomView>("room://state", (e) => h.state(e.payload)),
    listen<EndedEvent>("room://ended", (e) => h.ended(e.payload)),
    listen<{ message: string }>("room://rejected", (e) => h.rejected(e.payload.message)),
    listen<HostChangedEvent>("room://host-changed", (e) => h.hostChanged(e.payload)),
    listen<boolean>("room://reconnecting", (e) => h.reconnecting(e.payload)),
    listen<ShareStoppedEvent>("share://stopped", (e) => h.shareStopped(e.payload)),
    listen<HandoffEvent>("share://handoff", (e) => h.handoff(e.payload)),
    listen<SongView[]>("room://playing", (e) => h.playing(e.payload)),
    listen<ProgressView[]>("room://progress", (e) => h.progress(e.payload)),
    listen<FetchProgress>("queue://fetch", (e) => h.fetchProgress(e.payload)),
    listen<LinkEvent>("invite://link", (e) => h.link(e.payload)),
    listen<GateUi>("invites://gate", (e) => h.gate(e.payload)),
    listen<{ device: string }>("room://knocking", (e) => h.knocking(e.payload.device)),
    listen<Loved>("room://loved", (e) => h.loved(e.payload)),
    listen<PressedEvent>("room://pressed", (e) => h.pressed(e.payload)),
    listen<BubbleView>("room://bubble", (e) => h.bubble(e.payload)),
  ]);
  return () => offs.forEach((off) => off());
}
