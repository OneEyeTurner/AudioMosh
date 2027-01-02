// The Rust side as Storybook plays it: a world of canned answers, a table of the commands the app
// invokes, and the events Rust would emit. A command with no entry rejects and is listed in
// `unhandled`, which `smoke.mjs` reads.
import { action } from "storybook/actions";
import type { Intent } from "../../src/lib/api";
import type { FriendInviteView, InviteFriendsView } from "../../src/lib/friendInvites";
import { BARS } from "../../src/lib/levels";
import type { CameBack } from "../../src/lib/silencing";
import { CAME_BACK, SAYS, STAYED_SILENT, TAP_SAYS, UNKNOWN } from "../fixtures/silencing";
import { defaultWorld, type World } from "../fixtures/world";

export let world: World = defaultWorld();

/** Ends the sign-in that waits for the browser, which no story has, so only Cancel ends it. */
let cancelSignIn: (() => void) | null = null;

type Listener = (event: { event: string; id: number; payload: unknown }) => void;
const listeners = new Map<string, Set<Listener>>();
export const unhandled: string[] = [];

const logInvoke = action("invoke");
let started = performance.now();
let levels: ReturnType<typeof setInterval> | undefined;

export function reset(next: World = defaultWorld()) {
  world = next;
  unhandled.length = 0;
  cancelSignIn = null;
  listeners.clear();
  setLevels(false);
  started = performance.now();
  for (const key of Object.keys(localStorage)) if (key.startsWith("audiomosh.")) localStorage.removeItem(key);
}

export function emit(event: string, payload: unknown) {
  for (const f of listeners.get(event) ?? []) f({ event, id: 0, payload: structuredClone(payload) });
}

export function listen(event: string, f: Listener): () => void {
  const set = listeners.get(event) ?? new Set();
  listeners.set(event, set.add(f));
  // What the room had already said by the time the page listens.
  const sticky = world.events[event];
  if (sticky !== undefined) queueMicrotask(() => set.has(f) && f({ event, id: 0, payload: structuredClone(sticky) }));
  return () => set.delete(f);
}

/** A 120 bpm kick under a moving spectrum while the page asks for levels, so the stage visuals
 * and the saucers have something to move to. */
function setLevels(on: boolean) {
  clearInterval(levels);
  levels = undefined;
  if (!on) return;
  let n = 0;
  levels = setInterval(() => {
    n++;
    const kick = Math.exp(-(n % 15) / 3);
    const bands = Array.from({ length: BARS }, (_, i) => Math.round(i < 2 ? 40 + 210 * kick : 90 + 60 * Math.sin(n / 7 + i * 1.3) + 40 * kick));
    emit("stage://levels", [...bands, Math.floor(n / 15) % 256]);
  }, 1000 / 30);
}

/** 50 packets a second each way, which is what makes the stage read as playing. */
function stats() {
  const sent = world.sounding ? Math.round((performance.now() - started) / 20) : 0;
  return {
    packetsSent: sent,
    packetsReceived: sent,
    underruns: 0,
    streams: (world.room?.room.seats ?? []).map((s) => ({ ...s.key, received: sent, lost: 0, late: 0, underruns: 0, errorMs: 0 })),
    drops: { malformed: 0, unpublished: 0, rateLimited: 0, sendFailed: 0, localFull: 0, intentsRateLimited: 0, bubblesHushed: 0 },
  };
}

function roomIntent(intent: Intent) {
  // Only the mode and its lock, so the mode picker works. Every other intent is logged and changes nothing.
  if (!world.room || (intent.kind !== "setMode" && intent.kind !== "setModeLock")) return;
  const room = world.room.room;
  const hosting = room.me === room.host;
  if (intent.kind === "setModeLock") {
    if (!hosting) return Promise.reject("only the host can do that");
    room.modeLocked = intent.locked;
  } else {
    if (!hosting && room.modeLocked) return Promise.reject("The host locked the mode.");
    room.mode = { kind: intent.mode };
    room.modeBy = room.me;
    room.turns = null;
  }
  room.epoch++;
  emit("room://state", room);
}

const opened = () => ({ room: world.joinRoom });

/** Changes what a sticky event last said, and says it again. */
function resend<T>(event: string, change: (last: T) => T) {
  const next = change(world.events[event] as T);
  world.events = { ...world.events, [event]: next };
  emit(event, next);
}

function inviteFriend(id: string) {
  resend<InviteFriendsView>("friends://invitable", (v) =>
    v.kind === "signedOut" ? v : { ...v, online: v.online.map((f) => (f.key === id ? { ...f, offer: "invited" } : f)) },
  );
}

const dropFriendInvite = (id: string) => resend<FriendInviteView[]>("friends://invites", (all) => all.filter((i) => i.from.key !== id));

function join() {
  if (world.join === "knock") {
    queueMicrotask(() => emit("room://knocking", { device: "K7Q2-9F4M" }));
    return new Promise(() => {});
  }
  return opened();
}

function signIn() {
  if (cancelSignIn) return Promise.reject("A Discord sign-in is already waiting in your browser.");
  const before = world.discord;
  // As Rust does: signed in, Discord is asked again only while there is no friends list.
  if (before.kind === "signedIn" && before.friends !== null) return before;
  world.discord = { kind: "signingIn" };
  return new Promise((_, reject) => {
    cancelSignIn = () => {
      world.discord = before;
      reject("Sign-in was cancelled.");
    };
  });
}

/** A story that opens mid sign-in has no waiting command, so the answer is the event. */
function cancel() {
  if (cancelSignIn) cancelSignIn();
  else emit("discord-account", (world.discord = { kind: "signedOut" }));
  cancelSignIn = null;
}

/** Every command `app/src` invokes. `smoke.mjs` fails when one is missing here. */
type Args = Record<string, any>;
const commands: Record<string, (args: Args) => unknown> = {
  app_info: () => world.info,
  discord_share: () => world.info.discordShare,
  discord_account: () => world.discord,
  discord_sign_in: signIn,
  discord_cancel_sign_in: cancel,
  discord_sign_out: () => (world.discord = { kind: "signedOut" }),
  discord_refresh: () => world.discord,
  discord_join_refused: () => world.joinRefused,
  list_apps: () => (world.listsFail ? Promise.reject(world.listsFail.apps) : world.apps),
  list_input_devices: () => (world.listsFail ? Promise.reject(world.listsFail.inputs) : world.inputs),
  list_output_devices: () => world.outputs,
  current_room: () => world.room,
  host_room: opened,
  join_room: join,
  join_invite: join,
  join_friend_room: join,
  friends_view: () => world.friends,
  rejoin_room: join,
  invite_friend: ({ id }) => inviteFriend(id),
  invitable_friends: () => world.events["friends://invitable"] ?? null,
  friend_invites: () => world.events["friends://invites"] ?? [],
  invite_friends_open: () => {},
  copy_member_link: () => {},
  mute_friend_invites: ({ id }) => dropFriendInvite(id),
  muted_invites: () => world.muted,
  unmute_friend_invites: ({ id }) => void (world.muted = world.muted.filter((f) => f.key !== id)),
  check_friend_invite: () => {},
  join_friend_invite: ({ id }) => {
    dropFriendInvite(id);
    return opened();
  },
  dismiss_friend_invite: ({ id }) => dropFriendInvite(id),
  cancel_join: () => {},
  recent_rooms: () => world.recent,
  take_resume: () => null,
  prepare_restart: () => {},
  before_relaunch: () => {},
  copy_invite: () => ({ id: 1, expiresMs: Date.now() + 3_600_000, approval: true, onePerson: false, discord: false }),
  copy_invite_again: () => ({ id: 1, expiresMs: null, approval: true, onePerson: false, discord: false }),
  revoke_invite: () => {},
  revoke_all_invites: () => {},
  set_invite_approval: () => {},
  admit_knock: () => {},
  deny_knock: () => {},
  forget_known: () => {},
  invite_gate: () => world.gate,
  pending_invite: () => world.inbox,
  choose_invite: () => world.inbox,
  forget_invite: () => void (world.inbox = { pending: null, offered: null, version: world.inbox.version + 1 }),
  leave_room: () => void (world.room = null),
  share: () => 7,
  set_show_playing: () => {},
  seek_queue: () => {},
  set_handoff: () => {},
  set_stage_levels: ({ on }) => setLevels(on),
  stop_share: () => {},
  set_menu: () => {},
  set_stage_level: ({ level }) => void (world.settings.stageLevel = level),
  set_nudge: ({ ms }) => void (world.settings.nudgeMs = ms),
  set_output: () => {},
  room_intent: ({ intent }) => roomIntent(intent),
  press: () => {},
  kick: () => {},
  transfer_host: () => {},
  stats,
  enqueue_files: () => [],
  enqueue_url: () => "A queued link",
  cancel_url: () => {},
  search_youtube: () => world.hits,
  cancel_search: () => {},
  search_thumbnail: () => null,
  url_support: () => world.tools,
  tools_status: () => world.tools,
  install_tools: () => world.tools,
  cancel_tools: () => {},
  update_tools: () => ({ tools: world.tools, message: "Both are up to date.", failed: false }),
  remove_tools: () => world.tools,
  update_info: () => ({ blocker: world.update ? null : "this is Storybook" }),
  check_update: () => ({
    channel: world.settings.updateChannel,
    update: world.update && { rid: 1, currentVersion: "1.0.0", version: world.update, rawJson: {}, toStable: false },
  }),
  library_list: () => world.library,
  library_add_files: () => ({ failed: [], library: world.library }),
  library_remove: ({ ids }) => {
    const entries = world.library.entries.filter((e) => !ids.includes(e.id));
    return (world.library = { ...world.library, entries, generation: world.library.generation + 1 });
  },
  library_queue: () => [],
  keep_queued: () => world.library,
  favorites: () => ({ favorites: world.favorites, notice: null }),
  add_favorite: () => ({ favorites: world.favorites, cover: null }),
  add_library_favorite: () => ({ favorites: world.favorites, cover: null }),
  remove_favorites: ({ keys }) => (world.favorites = world.favorites.filter((f) => !keys.includes(f.key))),
  favorite_covers: () => world.covers,
  queue_favorite: () => "A favorite",
  open_favorite_link: () => {},
  copy_favorites: ({ keys }) => keys.length,
  undo_remove_favorites: () => world.favorites,
  forget_removed_favorites: () => {},
  set_loves_current: () => {},
  get_settings: () => ({ settings: world.settings, notice: null }),
  set_settings: ({ settings }) => (world.settings = settings),
  reset_settings: () => (world.settings = defaultWorld().settings),
  open_page: () => {},
  show_log: () => {},
  test_silencing: () => (world.info.silencingTest === "macos" ? { kind: "ask" } : { kind: "done", verdict: "works", says: SAYS.works, secondWay: false }),
  answer_silencing_test: (a) => (a.heard === "music" ? { kind: "done", verdict: "notSilenced", says: TAP_SAYS.notSilenced, secondWay: true } : { kind: "done", verdict: "works", says: TAP_SAYS.works, secondWay: false }),
  crash_while_silencing: () => new Promise(() => {}),
  answer_silencing_crash: (a) => ({ yes: CAME_BACK, no: STAYED_SILENT, unknown: UNKNOWN })[a.back as CameBack],
  stop_silencing_test: () => {},
  say: () => {},
  temper_preview: () => ({ shares: { excited: 0.4, chill: 0.3, smug: 0.2, weird: 0.1 }, line: { text: "New song! Recalibrating my antennae.", feeling: "excited" } }),
  react: () => {},
};

/** Polled every second or so, so logging them would bury everything else. */
const QUIET = new Set(["stats", "discord_share"]);

export async function invoke(cmd: string, args: Args = {}): Promise<unknown> {
  // As over the real bridge: plain JSON both ways.
  const plain: Args = JSON.parse(JSON.stringify(args));
  // A ticket typed into a story stays out of the log, as it does in the app's own.
  if (!QUIET.has(cmd)) logInvoke(cmd, "ticket" in plain ? { ...plain, ticket: "<redacted>" } : plain);
  const handler = Object.hasOwn(commands, cmd) ? commands[cmd] : undefined;
  if (!handler) {
    unhandled.push(cmd);
    const message = `Storybook mock: no handler for command "${cmd}" (stories/tauri/backend.ts)`;
    console.warn(message);
    throw new Error(message);
  }
  const answer = await handler(plain);
  return answer === undefined ? undefined : structuredClone(answer);
}

// For `smoke.mjs`.
Object.assign(window, { __tauriMock: { unhandled, commands: Object.keys(commands), emit } });
