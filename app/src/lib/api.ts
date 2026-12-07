import { invoke } from "@tauri-apps/api/core";
import type { Settings } from "./settings";
import type { ToolsView, UpdateView } from "./youtube";
import { listen } from "@tauri-apps/api/event";
import type { InboxView, LinkEvent } from "./invite";

export type SourceKind = "apps" | "system" | "device" | "file";
export type ModeKind = "open" | "elected" | "roundRobin" | "queue";

export interface SourceView { id: number; label: string; kind: SourceKind }
export interface KeyView { member: number; source: number }
export interface MemberView { idx: number; name: string; peerShort: string; sources: SourceView[]; vote: KeyView | null; away: boolean }
export type ModeView =
  | { kind: "open" }
  | { kind: "elected" }
  | { kind: "roundRobin"; turnMs: number }
  | { kind: "queue" };
export interface QueueView { id: number; owner: number; title: string; durationMs: number | null }
/** The controls the stage bar may draw. The engine derives them from the room rules. */
export interface StageCan { skip: boolean; volume: boolean }
export interface NowPlayingView {
  key: KeyView;
  kind: "live" | "queued";
  role: "owner" | "host" | "guest";
  /** The queued entry's full title, else the source label. */
  title: string;
  sourceKind: SourceKind;
  entry: number | null;
  durationMs: number | null;
  can: StageCan;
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
}

/** "When someone else takes the stage", for one share. */
export type HandoffPolicy = "pause" | "mute" | "off";
/** What AudioMosh paused or muted for a share, and still has to undo. */
export type Held = "nothing" | "paused" | "muted";
export interface HandoffSupport { pause: boolean; mute: boolean; default: HandoffPolicy }
export interface HandoffView { source: number; policy: HandoffPolicy; held: Held }

export interface AppInfo {
  defaultName: string;
  os: string;
  discordShare: boolean;
  handoff: { apps: HandoffSupport; everything: HandoffSupport };
  /** This build can show AudioMosh on a Discord profile: it has a Discord application id. */
  discordPresence: boolean;
}
export interface AppEntry { name: string; binary: string | null }
export interface Joined { ticket: string; room: RoomView }
export interface Resumed extends Joined {
  listen: ListenMode;
  volumes: { member: number; source: number; gain: number }[];
  handoff: HandoffView[];
}

export interface AppPick { name: string; binary: string | null }

export type ShareSpec =
  | { kind: "apps"; apps: AppPick[] }
  | { kind: "everything" }
  | { kind: "device"; device: string | null }
  | { kind: "tone"; hz: number };

export type ListenMode = { kind: "stage" } | { kind: "solo"; member: number; source: number } | { kind: "mix" };

export type Intent =
  | { kind: "setMode"; mode: ModeKind; turnMs?: number }
  | { kind: "takeStage"; member: number; source: number }
  | { kind: "vote"; key: KeyView | null }
  | { kind: "skip"; id: number }
  | { kind: "removeQueued"; id: number }
  | { kind: "setHeir"; member: number | null };

export interface StreamStats {
  member: number; source: number; received: number; lost: number; late: number; underruns: number; errorMs: number;
}
export interface Drops { malformed: number; unpublished: number; rateLimited: number; sendFailed: number; localFull: number; intentsRateLimited: number }
export interface Stats { packetsSent: number; packetsReceived: number; underruns: number; streams: StreamStats[]; drops: Drops }

export interface EndedEvent { reason: "left" | "kicked" | "disconnected"; detail: string }
export interface ShareStoppedEvent { source: number; reason: string }
/** `to` hosts the room now. `from` hosted before, or is null when this member did and stepped
 * down. `lost` is set when the old host vanished. `ticket` is the new host's invite when `toMe`,
 * else empty: only the host invites. */
export interface HostChangedEvent { from: string | null; to: string; toMe: boolean; lost: boolean; ticket: string }
export interface HandoffEvent { source: number; held: Held }

/** Tauri rejects with a bare string; callers always get an Error. */
async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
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
  call<Joined>("join_room", { ticket, name, output });
/** Joins with the invite a link brought. `id` must still name the pending invite. */
export const joinInvite = (id: number, name: string, output: string | null) =>
  call<Joined>("join_invite", { id, name, output });
export const pendingInvite = () => call<InboxView>("pending_invite");
/** Keeps the invite `id` names when a second link asked which one to use. */
export const chooseInvite = (id: number) => call<InboxView>("choose_invite", { id });
export const forgetInvite = () => call<void>("forget_invite");
/** Leaves a marker so the relaunched app ignores the link in the arguments it repeats. */
export const beforeRelaunch = (on: boolean) => call<void>("before_relaunch", { on });
/** A host hands the room on unless `endForEveryone` is set. */
export const leaveRoom = (endForEveryone = false) => call<void>("leave_room", { endForEveryone });
/** `handoff` applies to app shares and "Everything" only. `null` picks the default. */
export const share = (spec: ShareSpec, label: string, handoff: HandoffPolicy | null) =>
  call<number>("share", { spec, label, handoff });
export const setHandoff = (source: number, policy: HandoffPolicy) => call<void>("set_handoff", { source, policy });
export const stopShare = (source: number) => call<void>("stop_share", { source });
export const setListen = (listenMode: ListenMode) => call<void>("set_listen", { listen: listenMode });
export const setVolume = (member: number, source: number, gain: number) =>
  call<void>("set_volume", { member, source, gain });
export const setOutput = (device: string | null) => call<void>("set_output", { device });
export const roomIntent = (intent: Intent) => call<void>("room_intent", { intent });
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

/** A link download in progress. `title` is the site's, once yt-dlp has named it. */
export interface FetchProgress { title: string | null; bytes: number }

export interface SettingsView { settings: Settings; notice: string | null }
export const getSettings = () => call<SettingsView>("get_settings");
export const saveSettings = (settings: Settings) => call<Settings>("set_settings", { settings });
export const resetSettings = () => call<Settings>("reset_settings");
/** Opens a page in the browser. The app knows the URLs: `releases` is this channel's. */
export const openPage = (page: "releases" | "repo") => call<void>("open_page", { page });

export interface RoomEvents {
  state(view: RoomView): void;
  ended(e: EndedEvent): void;
  rejected(message: string): void;
  hostChanged(e: HostChangedEvent): void;
  /** True while this member looks for the room after losing its host. */
  reconnecting(on: boolean): void;
  shareStopped(e: ShareStoppedEvent): void;
  handoff(e: HandoffEvent): void;
  fetchProgress(p: FetchProgress): void;
  link(e: LinkEvent): void;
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
    listen<FetchProgress>("queue://fetch", (e) => h.fetchProgress(e.payload)),
    listen<LinkEvent>("invite://link", (e) => h.link(e.payload)),
  ]);
  return () => offs.forEach((off) => off());
}
