import * as api from "./api";
import type { AppEntry, AppInfo, Drops, FetchProgress, HandoffPolicy, HandoffSupport, Intent, KeyView, LatencyView, MemberView, ModeKind, NowPlayingView, ProgressView, RoomView, Rule, ShareSpec, SongView, SourceKind } from "./api";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { AUDIO_EXTENSIONS, QUEUE_SOURCE, findMember, keyOf, sameKey } from "./util";
import { DEFAULT_SETTINGS, hostIntent, hostRule, migrate, type Settings } from "./settings";
import type { Category, Entry } from "./categories";
import { EMPTY_INBOX, INVALID_LINK, clock, lapseDelay, linkMessage, newer, tooSoon, type InboxView } from "./invite";
import { DEFAULT_LINK_SETTINGS, EMPTY_GATE, copiedText, nextSettle, settleCards, type GateUi, type LinkSettings, type Slot } from "./invites";
import { hostChangedText, iso, lovedText, newDeviceText } from "./notice";
import { resetToast, turnToast } from "./turns";
import { claimFor, claimLabel, NO_ENDS, spotlightFreed, type MyEnds } from "./spotlight";
import { joinOffer, multiNotice, seatMoves, takenOff } from "./join";
import { canChangeMode } from "./modes";
import { SEAT_LEVEL_MS, throttle, type Throttled } from "./throttle";
import { holdsStage } from "./seats";
import { heard, type Heard } from "./progress";
import { settleShare, syncShares, type MyShare, type ShareHandoff } from "./shares";
import {
  EMPTY_BOARD, FRESH_LIMITS, MAX_WORDS, addLine, announces, countsUnread, expire, hostCantShow, lineOf, nextExpiry, reactWait, reacted, receive, relive, spoken, typed,
  typedWait, wordsOk, type Board, type ChatLine, type Limits, type ReactionName,
} from "./bubbles";
import type { RecentRoom } from "./recent";
import type { FriendsView } from "./friends";
import { settleFriendCards, type FriendInviteView, type InviteFriendsView } from "./friendInvites";
import type { LibraryEntry } from "./library";
import { favoriteIndex, librarySong, loveKey, lovedSong, matchingKeys, stageSong, type FavoriteView, type StageSong } from "./favorites";
import { Cheers } from "./fans";
import { wonOver, type FeelingName, type Temperament, type Tint } from "./feelings";
import { DONE_MS, PRESS_WAIT_MS, answered, hostLeft, settled, started, type MediaKey, type Press } from "./presses";
import { markOf, shownMark, type MarkId } from "./marks";
import { parseBusy, type Busy } from "./lasers";
import { parseLatency } from "./latency";
import { parseNetwork } from "./network";
import type { Hearing, NetworkNow } from "./network";
import { decode } from "./look";
import { ADDED_MS, PassingLine } from "./passing";
import type { DiscordWarning } from "./discord";
import type { DiscordAccount } from "./account";

/** A button on a toast; the toast closes after it runs. `aria` says what a press does, and is read
 * when the toast renders, so the name follows the room. */
export interface ToastAction { label: string; aria: () => string; run: () => void }
/** "spotlight": the stage is free in Open mode, with a button to take it. "join": a seat is free in
 * Multi, with a button to join. Both stay until used, dismissed or no longer on offer. */
/** `thumb`: a cover's `data:` URL, shown in place of the icon. */
export interface Toast {
  id: number;
  text: string;
  kind: "error" | "info" | "love" | "spotlight" | "join";
  action?: ToastAction;
  thumb?: string;
}
const isOffer = (k: Toast["kind"]) => k === "spotlight" || k === "join";

/** Where the lobby kept the name and the output before settings had a file. Read once, to move
 * them into settings. */
const MAX_PLAIN_TOASTS = 4;
const SEAT_LEVEL_ECHO_MS = 1500;
const NAME_KEY = "audiomosh.name";
const OUTPUT_KEY = "audiomosh.output";
const HANDOFF_EXPLAINED_KEY = "audiomosh.handoffExplained";
const ZERO_DROPS: Drops = { malformed: 0, unpublished: 0, rateLimited: 0, sendFailed: 0, localFull: 0, intentsRateLimited: 0, bubblesHushed: 0 };

const songsByKey = (songs: SongView[]) => Object.fromEntries(songs.map((s) => [keyOf(s.member, s.source), s]));
const progressByKey = (all: ProgressView[], now: number) => Object.fromEntries(all.map((p) => [keyOf(p.member, p.source), heard(p, now)]));
const errText = (e: unknown) => (e instanceof Error ? e.message : String(e));
/** Whether `v` is older than `cur`: snapshots order by (term, epoch). */
const older = (v: RoomView, cur: RoomView) => v.term < cur.term || (v.term === cur.term && v.epoch < cur.epoch);

class RoomStore {
  phase = $state<"lobby" | "connecting" | "room">("lobby");
  view = $state<RoomView | null>(null);
  /** The host's door: live links, guests waiting and how many devices are known. Empty on a
   * guest. Never a link or a token. */
  gate = $state<GateUi>(EMPTY_GATE);
  /** The knock cards, in the order they showed, with a moment's placeholder for one that went. */
  cards = $state<Slot[]>([]);
  #cardsAt = 0;
  #cardTimer: ReturnType<typeof setTimeout> | undefined;
  /** The invite panel's settings for new links. Each room starts with approval on. */
  linkSettings = $state<LinkSettings>({ ...DEFAULT_LINK_SETTINGS });
  invitePanel = $state(false);
  inviteFriendsOpen = $state(false);
  /** A Join from a room is asking whether its invite still stands. */
  checkingInvite = $state(false);
  /** The lobby is connecting to join a room, not to host one. */
  joining = $state(false);
  /** While a join waits for the host: this device's code, which the host compares. */
  knocking = $state<string | null>(null);
  /** The host let the last knock time out, so the lobby offers to knock again. */
  knockAgain = $state(false);
  #lastJoin: ((output: string | null) => Promise<api.Joined>) | null = null;
  /** Counts joins, so one the user cancelled cannot touch a newer one. */
  #joinSeq = 0;
  /** Gate events since the page loaded, so a slower `inviteGate` reply never overwrites one. */
  #gateEvents = 0;
  /** Invite links the OS handed the app, without their tickets. */
  inbox = $state<InboxView>(EMPTY_INBOX);
  /** What the invite friends modal lists, or null until Rust says. */
  inviteFriends = $state<InviteFriendsView | null>(null);
  /** The invites friends sent me whose cards show: the ones not yet run out. */
  friendInvites = $state<FriendInviteView[]>([]);
  /** The invites as Rust last said them. */
  #heardInvites: FriendInviteView[] = [];
  /** When a card last came or went. */
  #friendInvitesAt = 0;
  #friendInviteTimer: ReturnType<typeof setTimeout> | undefined;
  /** Invite events since the page loaded, so a slower query never overwrites one. */
  #inviteEvents = 0;
  #invitableEvents = 0;
  /** Rooms this device can go back to on its key, the newest first. */
  recent = $state<RecentRoom[]>([]);
  friends = $state.raw<FriendsView>({ kind: "off" });
  /** Friends events since the page loaded, so a slower `friendsView` reply never overwrites one. */
  #friendEvents = 0;
  #inboxAt = 0;
  #lapseTimer: ReturnType<typeof setTimeout> | undefined;
  /** The connection to the host dropped, and the room is being looked for. */
  reconnecting = $state(false);
  leaving = $state(false);

  /** The lobby's name field. It starts as the name in settings. */
  name = $state("");
  /** As the Rust side last saved them. Defaults until `init` loads them. */
  settings = $state<Settings>({ ...DEFAULT_SETTINGS });
  settingsReady = $state(false);
  outputDevices = $state<string[]>([]);
  os = $state("");
  /** What the build says of itself, or null before it answers. */
  appInfo = $state<AppInfo | null>(null);
  lobbyError = $state("");
  lobbyNotice = $state("");
  lobbyDetail = $state("");

  sequencerOpen = $state(false);
  /** When the latest room view arrived (`performance.now()`): a timed turn's `timeLeftMs` counts
   * down from it. */
  viewAt = $state(0);

  inPps = $state(0);
  outPps = $state(0);
  underruns = $state(0);
  drops = $state<Drops>(ZERO_DROPS);
  streamPps = $state<Record<string, number>>({});
  discord = $state(false);
  /** AudioMosh cannot see a Discord share on macOS, so a room there reminds the user until they
   * close the reminder. */
  get discordWarning(): DiscordWarning | null {
    if (this.os !== "macos") return this.discord ? "live" : null;
    return this.settingsReady && this.settings.discordShareReminder ? "reminder" : null;
  }
  /** This build can show AudioMosh on a Discord profile. */
  presenceAvailable = $state(false);
  /** The Discord sign-in, as Rust last said. */
  discordAccount = $state.raw<DiscordAccount>({ kind: "signedOut" });
  /** Discord refused the Join button on my profile, as Rust last said. */
  discordJoinRefused = $state(false);
  /** Counts news of the refusal, so a slower reply never overwrites it. */
  #refusedNews = 0;
  /** Why the last sign-in or sign-out did not finish, or "". */
  discordError = $state("");
  /** Counts news of the account, so a slower reply never overwrites it. */
  #accountNews = 0;

  shares = $state<MyShare[]>([]);
  apps = $state<AppEntry[]>([]);
  appsError = $state("");
  appsLoading = $state(false);
  inputDevices = $state<string[]>([]);
  /** Why the share sheet has no input devices, or empty. */
  inputsError = $state("");

  /** What pausing and muting can do here, by share kind. Null until the app answers. */
  handoffSupport = $state<{ apps: HandoffSupport; everything: HandoffSupport } | null>(null);
  /** By source id, for live app and "Everything" shares. */
  handoff = $state<Record<number, ShareHandoff>>({});
  /** The one-time explanation was read. */
  handoffExplained = $state(localStorage.getItem(HANDOFF_EXPLAINED_KEY) === "1");
  /** The hand-off acted for the first time and the explanation shows. */
  handoffExplain = $state(false);
  /** What the room's shares play, by `keyOf(member, source)`. */
  songs = $state<Record<string, SongView>>({});
  /** "Show what's playing", by source id, for live app and "Everything" shares. */
  showPlaying = $state<Record<number, boolean>>({});
  /** The last media key this window pressed on the stage: waiting for its answer, or done a
   * moment ago. Raw, so a timer can tell whether the press it was set for is still the one. */
  press = $state.raw<Press | null>(null);

  toasts = $state<Toast[]>([]);
  /** How many of my intents the host has refused, so a list that shows a move it sent can tell. */
  refusals = $state(0);
  /** The Share sheet is open. The spotlight toast opens it too. */
  shareSheet = $state(false);
  /** This machine's favorite songs, the newest first, as Rust saved them. */
  favorites = $state<FavoriteView[]>([]);
  /** `favorites` by song, which every heart reads. */
  favoriteIndex = $derived(favoriteIndex(this.favorites));
  /** A favorite is being saved or removed, so the heart waits. */
  favoriteBusy = $state(false);
  /** Counts saves from a heart, so the Favorites button bumps on each. */
  favoriteSaves = $state(0);

  /** What the room's aliens say and react with, as this screen shows it. */
  board = $state<Board>(EMPTY_BOARD);
  /** The last bubble a screen reader heard, for the polite live region. */
  bubbleSaid = $state("");
  /** Who last took or gave up a seat in Multi, for the stage card's polite live region. */
  stageSaid = $state("");
  /** Why the say box or the reaction picker cannot send yet, or "". */
  sayError = $state("");
  /** The room's chat history, newest last (`addLine` keeps `LOG_MAX`). */
  chat = $state<ChatLine[]>([]);
  /** How many lines came since the history was last open. */
  unread = $state(0);
  /** The chat history is open. */
  chatOpen = $state(false);
  /** Members at work in a menu that covers their room, as the host last said. Which menu, never
   * what is in it. */
  busy = $state<Busy[]>([]);
  /** Each guest's delay to the host, as the host last said. The host has no row. */
  latency = $state<LatencyView[]>([]);
  hearing = $state<Hearing>({ kind: "idle" });
  /** What Settings shows under Right now, or null until the room's first reading. */
  network = $state<NetworkNow | null>(null);
  /** Members whose alien flew from its card to the control of their menu on this screen.
   * `MenuPresence` keeps it, so each card's alien fades while it is away. */
  away = $state<Record<number, true>>({});

  /** The temperament sheet is open. `App` shows it, over Settings when that is open. */
  temperOpen = $state(false);
  /** What opened the sheet, so closing it gives focus back: the status bar's button or Settings'.
   * Null once it is gone from the page, when the test id below is tried instead. */
  temperFrom: HTMLElement | null = null;

  /** Settings is open. `App` shows it, so it stays open when the user enters or leaves a room. */
  settingsOpen = $state(false);
  /** Where Settings opened: the lobby's alien, Library's link, or a gear (null). */
  settingsAt = $state<Entry | null>(null);
  /** The category Settings shows. Kept while the app runs, so the gear reopens where the user left
   *  off. Never saved to settings.json. */
  settingsTab = $state<Category>("profile");

  /** Files are being dragged over the window. */
  dragging = $state(false);
  /** Takes dropped files while a dialog wants them, as the open library does. Null: a drop
   * queues them, in a room. */
  dropInto: ((paths: string[]) => void) | null = null;
  /** Files are being added to the queue. */
  adding = $state(false);
  /** How far each share has played, by `keyOf`, in heard time, as the room shows it. Empty in a
   * room whose host runs AudioMosh 0.4.0, and for a share whose player gives no timeline. */
  progress = $state<Record<string, Heard>>({});
  /** The pasted link being downloaded, or null. Only this machine fetches it. */
  fetching = $state<FetchProgress | null>(null);
  linkError = $state("");
  /** The title of the link just queued, for "Added … to the queue.". It goes by itself after `ADDED_MS`. */
  linkAdded = $state("");
  #added = new PassingLine((title) => (this.linkAdded = title), ADDED_MS);

  // A bubble the floor hushed is the room keeping quiet, not a fault, so it stays out of the total.
  dropsTotal = $derived.by(() => {
    const { bubblesHushed: _, ...faults } = this.drops;
    return Object.values(faults).reduce((a, b) => a + b, 0);
  });
  /** Some seat on stage sounds. */
  stagePlaying = $derived(!!this.view?.seats.some((s) => this.seatPlaying(s.key)));
  stageSounding = $derived(!!this.view?.seats.some((s) => this.seatSounding(s.key)));
  /** The first seat shows a song its player holds paused. Audio may still flow (a capture sends
   * silence), so the stage card says Paused, not Playing, and the stage bars can read this. */
  stagePaused = $derived(!!this.view?.stage && this.seatPaused(this.view.stage));

  /** The seat's stream sends audio: mine goes out, a friend's comes in. */
  seatPlaying(k: KeyView): boolean {
    const v = this.view;
    if (!v) return false;
    if (k.member === v.me) return this.outPps > 0;
    return (this.streamPps[keyOf(k.member, k.source)] ?? 0) > 0;
  }
  seatSounding(k: KeyView): boolean {
    return this.seatPlaying(k) && !this.seatPaused(k);
  }
  /** The seat's live share plays a song its player holds paused. */
  seatPaused(k: KeyView): boolean {
    const np = this.view?.seats.find((s) => sameKey(k, s.key.member, s.key.source));
    return np?.kind === "live" && this.songs[keyOf(k.member, k.source)]?.paused === true;
  }

  /** The mark the room shows on `m` while it is on stage, or null when it is not. Your own mark
   * comes from your settings, so it shows the moment you pick it. */
  stageMarkOf(m: MemberView): MarkId | null {
    const v = this.view;
    if (!v || !holdsStage(v, m.idx)) return null;
    const mine = m.idx === v.me;
    return shownMark(mine ? markOf(this.settings.stageMark) : markOf(m.stageMark), this.settings.othersMarks, mine);
  }

  get output() {
    return this.settings.output;
  }

  songOf(np: NowPlayingView | null | undefined): StageSong | null {
    return stageSong(np, np?.kind === "live" ? this.songFor(np.key) : undefined, this.view?.stageLink ?? null);
  }

  /** The song the stage card shows, which its heart favorites, or null. */
  get stageSong(): StageSong | null {
    return this.songOf(this.view?.nowPlaying);
  }

  lovedSong = $derived(lovedSong(this.favoriteIndex, (this.view?.seats ?? []).map((s) => this.songOf(s))));

  #timers: ReturnType<typeof setInterval>[] = [];
  #boardTimer: ReturnType<typeof setTimeout> | undefined;
  #heardAt: number | null = null;
  /** This member's own limits, as the host's floor keeps them. */
  #limits: Limits = FRESH_LIMITS;
  /** The settings as the Rust side last saved them. `settings` adds the saves still on their
   * way. */
  #saved: Settings = { ...DEFAULT_SETTINGS };
  /** Saves and resets run one at a time, in order, so each starts from the one before. */
  #writes: Promise<unknown> = Promise.resolve();
  #pendingWrites = 0;
  /** The computer's name, which the lobby offers when settings have none. */
  #defaultName = "";
  #prev: { t: number; s: api.Stats } | null = null;
  /** What I last did that can empty the stage, so its spotlight toast skips me. */
  #ends: MyEnds = NO_ENDS;
  #toastId = 0;
  #pressTimer: ReturnType<typeof setTimeout> | undefined;
  /** Counts rooms entered, so a reply from an earlier room is told apart. Guests have no ticket. */
  #rooms = 0;
  /** Counts link fetches, so one that ends after a Leave or a cancel touches no newer state. */
  #fetchSeq = 0;
  #cancelled = 0;

  async init(): Promise<() => void> {
    await this.#loadSettings();
    void this.#loadFavorites();
    const off = await api.subscribe({
      state: (v) => this.#onState(v),
      // A Leave sends no event: `leave` goes to the lobby itself.
      ended: (e) => {
        if (e.reason === "disconnected") this.#toLobby("Disconnected", e.detail);
        else if (e.reason === "ended") this.#toLobby("The host ended the room.");
        else this.#toLobby("The host removed you from the room.");
      },
      rejected: (m) => {
        this.refusals++;
        this.toast(m);
      },
      hostChanged: (e) => {
        if (this.phase !== "room") return;
        this.reconnecting = false;
        const text = hostChangedText(e);
        if (e.toMe && e.how === "stayed") this.toast(text, "info", { label: "Copy invite link", aria: () => "Copy invite link", run: () => void this.copyInvite() });
        else this.toast(e.toMe ? `${text} Copy an invite link to bring someone in.` : text, "info");
        // Settings for new links start over with the new host.
        if (e.toMe) this.linkSettings = { ...DEFAULT_LINK_SETTINGS };
        // The last host's answer to a press in flight never comes.
        const left = hostLeft(this.press);
        this.#setPress(left.press);
        if (left.message) this.toast(left.message);
        // So do bubbles: the new host's floor counts ids from 0 and keeps fresh limits.
        this.board = EMPTY_BOARD;
        this.#limits = FRESH_LIMITS;
        // The new host's board starts empty; each member tells it their menu again.
        this.busy = [];
        this.latency = [];
      },
      reconnecting: (on) => {
        if (this.phase === "room") this.reconnecting = on;
      },
      gate: (g) => {
        this.#gateEvents++;
        if (this.phase === "room") this.#setGate(g);
      },
      // Like the songs, a room may send its friends before the join returns. Leaving clears them.
      inviteFriends: (view) => {
        this.#invitableEvents++;
        this.inviteFriends = view;
      },
      friendInvites: (invites) => {
        this.#inviteEvents++;
        this.#heardInvites = invites;
        this.#settleFriendInvites();
      },
      knocking: (device) => {
        if (this.phase === "connecting") this.knocking = device;
      },
      loved: (e) => {
        if (this.phase === "room") this.toast(lovedText(e), "love");
      },
      friendNewDevice: (name) => {
        if (this.phase === "room") this.toast(newDeviceText(name), "info");
      },
      pressed: (e) => {
        const a = answered(this.press, e, performance.now());
        this.#setPress(a.press);
        if (a.message) this.toast(a.message);
      },
      bubble: (b) => {
        const v = this.view;
        if (this.phase !== "room" || !v) return;
        const now = performance.now();
        this.board = receive(expire(this.board, now), b, now);
        this.#armBoard();
        const from = findMember(v, b.from);
        if (from) {
          const line = lineOf(b, from.name, decode(from.look, from.avatar), Date.now());
          this.chat = addLine(this.chat, line);
          if (!this.chatOpen && b.from !== v.me && countsUnread(line, this.settings.chatHandOnly)) this.unread++;
        }
        if (from && announces(b, this.#heardAt, now)) {
          this.bubbleSaid = relive(this.bubbleSaid, spoken(b, from.name, b.from === v.me));
          this.#heardAt = now;
        }
      },
      shareStopped: (e) => this.#settle(this.#record(e.source), e.reason),
      handoff: (e) => {
        const h = this.handoff[e.source];
        if (!h) return; // a share that already stopped
        h.held = e.held;
        if (e.trouble) this.toast(e.trouble, "error", undefined, undefined, true);
        if (e.held !== "nothing" && !this.handoffExplained) this.handoffExplain = true;
      },
      // A room sends its songs as it opens, before the join returns, so they count in any phase.
      // Leaving clears them, and the next room's first event replaces them.
      playing: (songs) => {
        this.songs = songsByKey(songs);
      },
      progress: (all) => {
        this.progress = progressByKey(all, performance.now());
      },
      fetchProgress: (p) => {
        if (this.fetching) this.fetching = p;
      },
      link: (e) => {
        const shown = this.inbox.pending?.id;
        this.#setInbox(e.inbox);
        // The card on screen lapsed in Rust a moment before this link took its place.
        if (this.phase === "lobby" && e.arrived === "pending" && shown !== undefined && shown !== e.inbox.pending?.id) {
          this.lobbyNotice = "A new invite link replaced one that had lapsed. Check the host device before you join.";
        }
        const m = linkMessage(e.arrived, this.phase);
        if (this.phase !== "lobby") {
          if (m) this.toast(m.text, m.kind);
        } else if (m) this.lobbyError = m.text;
        else if (this.lobbyError === INVALID_LINK) this.lobbyError = "";
      },
      discordAccount: (a) => this.#setAccount(a),
      discordJoinRefused: (on) => {
        this.#refusedNews++;
        this.discordJoinRefused = on;
      },
    });
    // Not news: the lobby's refresh may be on its way, and its answer is the newer one.
    const atAccount = this.#accountNews;
    api.discordAccount().then((a) => {
      if (atAccount === this.#accountNews) this.discordAccount = a;
    }, this.#fail);
    const atRefused = this.#refusedNews;
    api.discordJoinRefused().then((on) => {
      if (atRefused === this.#refusedNews) this.discordJoinRefused = on;
    }, this.#fail);
    // Like the songs, a room may send its board before the join returns. Leaving clears it.
    const offBusy = await api.onBusy((raw) => (this.busy = parseBusy(raw)));
    const offLatency = await api.onLatency((raw) => (this.latency = parseLatency(raw)));
    const offHearing = await api.onHearing((hearing) => (this.hearing = hearing));
    const offNetwork = await api.onNetwork((raw) => (this.network = parseNetwork(raw)));
    const offFriends = await api.onFriends((view) => {
      this.#friendEvents++;
      this.friends = view;
    });
    void this.#loadFriends();
    void this.#loadFriendInvites();
    // A link that launched the app arrived before this page listened.
    void this.#loadInbox();
    // A drag only counts in a room or the library, and only when it carries files: text dragged
    // in has no paths.
    const offDrop = await getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      const into = this.dropInto;
      if (p.type === "enter") this.dragging = (into !== null || this.phase === "room") && p.paths.length > 0;
      else if (p.type !== "over") this.dragging = false;
      if (p.type !== "drop") return;
      if (into) {
        if (p.paths.length) into(p.paths);
        else this.toast("Drop audio files from your file manager to add them.");
      } else if (this.phase === "room") {
        if (p.paths.length) void this.enqueueFiles(p.paths);
        else this.toast("Drop audio files from your file manager to queue them.");
      }
    });
    api.appInfo().then(
      (info) => {
        this.appInfo = info;
        this.os = info.os;
        this.discord = info.discordShare;
        this.presenceAvailable = info.discordPresence;
        this.handoffSupport = info.handoff;
        this.#defaultName = info.defaultName;
        if (!this.name) this.name = info.defaultName;
      },
      (e) => this.toast(errText(e)),
    );
    void this.refreshOutputs();
    api.currentRoom().then((r) => {
      if (!r) return void this.#afterLaunch();
      if (this.phase !== "lobby") return;
      this.handoff = Object.fromEntries(r.handoff.map((h) => [h.source, { policy: h.policy, held: h.held }]));
      this.showPlaying = Object.fromEntries(r.showPlaying.map((s) => [s.source, s.show]));
      this.songs = songsByKey(r.playing);
      this.progress = progressByKey(r.progress, performance.now());
      this.hearing = r.hearing;
      this.#openRoom(r);
      void this.#loadInvitable();
      // A link the old page was fetching has no progress or Cancel here, so stop it.
      api.cancelUrl().catch(() => {});
    }, this.#fail);
    return () => {
      off();
      offBusy();
      offLatency();
      offHearing();
      offNetwork();
      offFriends();
      offDrop();
    };
  }

  async #loadSettings() {
    try {
      const { settings, notice } = await api.getSettings();
      this.#saved = settings;
      this.settings = settings;
      if (notice) this.toast(notice);
    } catch (e) {
      this.toast(errText(e));
    }
    const old = { name: localStorage.getItem(NAME_KEY), output: localStorage.getItem(OUTPUT_KEY) || null };
    const patch = migrate(this.settings, old);
    if (!patch || (await this.saveSettings(patch, false)) === null) {
      localStorage.removeItem(NAME_KEY);
      localStorage.removeItem(OUTPUT_KEY);
    }
    // A name that could not be saved this time still fills the lobby.
    this.name = this.settings.name || patch?.name || "";
    this.settingsReady = true;
  }

  async #loadFriends() {
    const seen = this.#friendEvents;
    try {
      const view = await api.friendsView();
      if (this.#friendEvents === seen) this.friends = view;
    } catch {
      // The rail stays off, and the lobby works without it.
    }
  }

  async #loadFriendInvites() {
    const seen = this.#inviteEvents;
    try {
      const invites = await api.friendInvites();
      if (this.#inviteEvents !== seen) return;
      this.#heardInvites = invites;
      this.#settleFriendInvites();
    } catch {
      // No card until the next change.
    }
  }

  async #loadInvitable() {
    const seen = this.#invitableEvents;
    const room = this.#rooms;
    try {
      const view = await api.invitableFriends();
      if (this.#invitableEvents === seen && this.#rooms === room && this.phase === "room") this.inviteFriends = view;
    } catch {
      // The modal lists no friends until the next change.
    }
  }

  async #loadFavorites() {
    try {
      const { favorites, notice } = await api.favorites();
      this.favorites = favorites;
      if (notice) this.toast(notice);
    } catch (e) {
      this.toast(errText(e));
    }
  }

  /** True when the room has won `m`'s alien over: enough of the other members love the song on
   * stage, by `m`'s Easy to win step, for it to bob along though `m` does not love it. */
  wonOver(m: MemberView): boolean {
    const v = this.view;
    if (!v || m.lovesCurrent) return false;
    const others = v.members.filter((o) => o.idx !== m.idx);
    return wonOver(m.temperament?.easy ?? 2, others.filter((o) => o.lovesCurrent).length, others.length);
  }

  /** Opens the temperament sheet, which gives focus back to `from` on close. */
  openTemper(from: HTMLElement | null) {
    this.temperFrom = from;
    this.temperOpen = true;
  }

  /** Saves your temperament. Each change saves at once, as the alien maker does. */
  saveTemperament(temperament: Temperament): Promise<string | null> {
    return this.saveSettings({ temperament });
  }

  /** Saves the tint around your bubbles. */
  saveTint(bubbleTint: Tint): Promise<string | null> {
    return this.saveSettings({ bubbleTint });
  }

  #lovesSent = "";
  #cheers = new Cheers();
  /** True once per member and song on stage, when the member starts to love it: its alien cheers.
   * In Multi the flag stands for a song on any seat, and only the host knows which, so the alien
   * cheers when the flag turns on. */
  cheers(m: MemberView): boolean {
    const song = this.view?.mode.kind === "multi" ? null : loveKey(this.stageSong, true);
    return this.#cheers.cheer(m.peerShort, m.lovesCurrent, song);
  }

  /** Tells the room whether a song on stage is one of my favorites, once per song and answer.
   * The host keeps it for the play on stage only. An answer the room could not take goes again
   * the next time the stage card changes. */
  announceLove(s: StageSong | null, on: boolean) {
    const key = loveKey(s, on);
    if (key === this.#lovesSent) return;
    this.#lovesSent = key;
    void api.setLovesCurrent(on && s ? { title: s.title, artist: s.artist, entry: s.entry } : null).catch(() => {
      // A key no answer has, so the same answer goes again.
      if (this.#lovesSent === key) this.#lovesSent = "\u0000";
    });
  }

  /** A seat's heart: favorites its song, or removes every favorite that is it. */
  async toggleFavorite(s: StageSong) {
    await this.#toggleFavorite(s.title, matchingKeys(this.favoriteIndex, s), () => api.addFavorite({ title: s.title, artist: s.artist, entry: s.entry }));
  }

  /** A Library entry's heart, as a seat's. */
  async toggleLibraryFavorite(e: LibraryEntry) {
    await this.#toggleFavorite(e.title, matchingKeys(this.favoriteIndex, librarySong(e)), () => api.addLibraryFavorite(e.id));
  }

  async #toggleFavorite(title: string, keys: string[], add: () => Promise<api.FavoriteAdded>) {
    if (this.favoriteBusy) return;
    this.favoriteBusy = true;
    try {
      if (keys.length) {
        this.favorites = await api.removeFavorites(keys);
        this.toast(`Removed ${title} from your favorites.`, "info");
      } else {
        const { favorites, cover } = await add();
        this.favorites = favorites;
        this.toast(`Saved ${title} to your favorites${cover ? ", with its cover" : ""}.`, "love", undefined, cover ?? undefined);
        this.favoriteSaves++;
      }
    } catch (e) {
      this.#fail(e);
    } finally {
      this.favoriteBusy = false;
    }
  }

  /** Queues `write` behind the saves before it. `settings` shows what it saves at once and
   * becomes the saved settings once the last queued write ends, so a failed save goes back. */
  #write<T>(show: Partial<Settings> | null, write: () => Promise<T>): Promise<T> {
    if (show) this.settings = { ...this.settings, ...show };
    this.#pendingWrites++;
    const run = this.#writes.then(write).finally(() => {
      if (--this.#pendingWrites === 0) this.settings = this.#saved;
    });
    this.#writes = run.catch(() => {});
    return run;
  }

  /** Saves `patch` over the saved settings. Returns null when it saved, or the reason it did
   * not, after a toast with `say`. */
  saveSettings(patch: Partial<Settings>, say = true): Promise<string | null> {
    return this.#write(patch, async () => {
      try {
        this.#saved = await api.saveSettings({ ...this.#saved, ...patch });
        return null;
      } catch (e) {
        if (say) this.toast(errText(e));
        return errText(e);
      }
    });
  }

  /** Saves the name the lobby offers. In the lobby, the name field follows, and an empty name
   * offers the computer's name. */
  async saveName(name: string): Promise<string | null> {
    const err = await this.saveSettings({ name: name.trim() }, false);
    if (err === null && this.phase === "lobby") this.name = this.settings.name || this.#defaultName;
    return err;
  }

  /** Puts every setting back to its default. A room's output follows. False when it failed,
   * after a toast. */
  async resetSettings(): Promise<boolean> {
    const prevOutput = this.output;
    const ok = await this.#write(null, async () => {
      try {
        this.#saved = await api.resetSettings();
        return true;
      } catch (e) {
        this.#fail(e);
        return false;
      }
    });
    if (!ok) return false;
    if (this.phase === "lobby") this.name = this.#defaultName;
    // What Rust saved: a save queued after the reset may still show on screen.
    const output = this.#saved.output;
    if (this.phase === "room" && prevOutput !== output) {
      try {
        await api.setOutput(output);
      } catch (e) {
        this.#fail(e);
      }
    }
    return true;
  }

  /** A toast with an action stays until it is dismissed or its offer ends, so its button has no
   * time limit. So does one that `stays`, which the person may need to act on later. Returns its id,
   * for `dismissToast`. */
  toast(text: string, kind: Toast["kind"] = "error", action?: ToastAction, thumb?: string, stays = false): number {
    const id = ++this.#toastId;
    const others = this.toasts.filter((t) => !isOffer(t.kind));
    const room = isOffer(kind) ? MAX_PLAIN_TOASTS : MAX_PLAIN_TOASTS - 1;
    const drop = new Set(others.slice(0, Math.max(0, others.length - room)).map((t) => t.id));
    this.toasts = [...this.toasts.filter((t) => !drop.has(t.id)), { id, text, kind, action, thumb }];
    if (!action && !stays) setTimeout(() => this.dismissToast(id), 7000);
    return id;
  }
  dismissToast(id: number) {
    this.toasts = this.toasts.filter((t) => t.id !== id);
  }
  #fail = (e: unknown) => this.toast(errText(e));

  #setAccount(a: DiscordAccount) {
    this.#accountNews++;
    this.discordAccount = a;
  }
  /** Waits for the whole sign-in in the browser. */
  async signInDiscord() {
    const before = this.discordAccount;
    this.discordError = "";
    this.#setAccount({ kind: "signingIn" });
    try {
      this.#setAccount(await api.discordSignIn());
    } catch (e) {
      // Rust knows what stands after a failure: the account from before, or none.
      const now = await api.discordAccount().catch(() => before);
      this.#setAccount(now);
      this.discordError = errText(e);
    }
  }
  async cancelDiscordSignIn() {
    try {
      await api.discordCancelSignIn();
    } catch (e) {
      this.discordError = errText(e);
    }
  }
  async signOutDiscord() {
    this.discordError = "";
    try {
      this.#setAccount(await api.discordSignOut());
    } catch (e) {
      this.discordError = errText(e);
    }
  }
  /** As the lobby opens. A failure says nothing: the account stays as it was. */
  async refreshDiscord() {
    const at = this.#accountNews;
    try {
      const a = await api.discordRefresh();
      if (at === this.#accountNews) this.#setAccount(a);
    } catch (e) {
      console.warn("Discord refresh:", errText(e));
    }
  }

  async refreshOutputs() {
    try {
      this.outputDevices = await api.listOutputDevices();
    } catch (e) {
      this.#fail(e);
      return;
    }
    if (this.output !== null && !this.outputDevices.includes(this.output)) this.#saveOutput(null);
  }
  #saveOutput(device: string | null) {
    void this.saveSettings({ output: device });
  }
  /** Saves the output, and plays to it now in a room. The lobby has nothing playing. */
  async chooseOutput(device: string | null) {
    const prev = this.output;
    this.#saveOutput(device);
    if (this.phase !== "room") return;
    try {
      await api.setOutput(device);
    } catch (e) {
      this.#saveOutput(prev);
      this.#fail(e);
    }
  }

  #setInbox(v: InboxView) {
    // A reply computed before a link arrived can land after the link's event.
    if (!newer(v, this.inbox)) return;
    this.inbox = v;
    this.#inboxAt = Date.now();
    // Rust lapses an invite after 10 minutes. The card goes with it, so a later link never
    // takes over a card the user is still looking at.
    clearTimeout(this.#lapseTimer);
    const delay = lapseDelay(v);
    if (delay !== null) this.#lapseTimer = setTimeout(() => void this.#loadInbox(), delay);
  }
  async #loadInbox() {
    try {
      this.#setInbox(await api.pendingInvite());
    } catch (e) {
      this.#fail(e);
    }
  }
  /** Joins with the pending invite a link brought. Never called without a click. */
  joinInvite() {
    const p = this.inbox.pending;
    if (!p || tooSoon(this.#inboxAt, Date.now())) return Promise.resolve();
    return this.#enter((out) => api.joinInvite(p.id, this.name.trim(), out), false);
  }
  /** Keeps the pending invite or the one a second link offered. */
  async chooseInvite(id: number) {
    if (tooSoon(this.#inboxAt, Date.now())) return;
    try {
      this.#setInbox(await api.chooseInvite(id));
    } catch (e) {
      this.#fail(e);
      await this.#loadInbox();
    }
  }
  async forgetInvite() {
    try {
      await api.forgetInvite();
    } catch (e) {
      this.#fail(e);
    }
    await this.#loadInbox();
  }

  joinFriend = (room: string) => {
    const name = this.name.trim();
    return this.#enter((out) => api.joinFriendRoom(room, name, out), false);
  };
  /** Invites a friend to the room. False when the invite did not go. */
  async inviteFriend(id: string): Promise<boolean> {
    try {
      await api.inviteFriend(id);
      return true;
    } catch (e) {
      this.#fail(e);
      return false;
    }
  }
  /** Joins the room of the friend who invited me. Never called without a click. Like the link
   * card, it ignores a click just after the cards moved. From a room it first asks whether the
   * invite still stands, then leaves as Leave does, so a host's room goes on with the next member:
   * the card asks before that. */
  async joinFriendInvite(id: string) {
    if (tooSoon(this.#friendInvitesAt, Date.now()) || this.checkingInvite) return;
    if (this.phase === "room") {
      // In a room the knock cards sit above the invite cards, and move them.
      if (tooSoon(this.#cardsAt, Date.now())) return;
      this.checkingInvite = true;
      try {
        await api.checkFriendInvite(id);
      } catch (e) {
        this.#fail(e);
        return;
      } finally {
        this.checkingInvite = false;
      }
      // The room can end while Rust asks, and then the lobby already says why.
      if (this.phase === "room") await this.leave();
    }
    await this.#enter((out) => api.joinFriendInvite(id, this.name.trim(), out), false);
  }
  async dismissFriendInvite(id: string) {
    if (tooSoon(this.#friendInvitesAt, Date.now())) return;
    try {
      await api.dismissFriendInvite(id);
    } catch (e) {
      this.#fail(e);
    }
  }

  async muteFriendInvites(id: string) {
    if (tooSoon(this.#friendInvitesAt, Date.now())) return;
    try {
      await api.muteFriendInvites(id);
    } catch (e) {
      this.#fail(e);
    }
  }
  /** Tells Rust whether the invite friends modal shows. A failure says nothing: after a Leave
   * there is no room left to tell. */
  askFriends(open: boolean) {
    void api.inviteFriendsOpen(open).catch(() => {});
  }
  /** The modal's Copy link: the host's own link, or a member's. */
  async copyFriendLink() {
    if (this.view?.me === this.view?.host) return this.copyInvite();
    try {
      await api.copyMemberLink();
      // The code in it is replaced every 10 minutes.
      this.toast("Link copied. It works for up to 10 minutes, and the host may have to let them in.", "info");
    } catch (e) {
      this.#fail(e);
    }
  }

  host = () => this.#enter((out) => api.hostRoom(this.name.trim(), out), true);
  /** Goes back to a recent room. One that cannot take this device back leaves the list. */
  async rejoin(room: string) {
    const name = this.name.trim();
    await this.#enter((out) => api.rejoinRoom(room, name, out), false);
    if (this.phase === "lobby") await this.loadRecent();
  }
  async loadRecent() {
    try {
      this.recent = await api.recentRooms();
    } catch (e) {
      this.#fail(e);
    }
  }
  /** Lists the recent rooms, and rejoins the room an update restarted the app out of. */
  async #afterLaunch() {
    await this.loadRecent();
    const back = await api.takeResume().catch(() => null);
    if (back && this.phase === "lobby") await this.rejoin(back.room);
  }
  join(ticket: string) {
    const t = ticket.trim();
    if (!t) {
      this.lobbyError = "Paste a ticket first.";
      return Promise.resolve();
    }
    const name = this.name.trim();
    return this.#enter((out) => api.joinRoom(t, name, out), false);
  }
  /** After the host let a knock time out: the same join again. */
  knockAgainNow() {
    const again = this.#lastJoin;
    if (!again || !this.knockAgain) return Promise.resolve();
    return this.#enter(again, false);
  }
  /** Stops the join that is connecting or knocking. The host drops the knock. */
  async cancelJoin() {
    if (this.phase !== "connecting" || !this.joining) return;
    this.#joinSeq++;
    this.phase = "lobby";
    this.knocking = null;
    this.#lastJoin = null;
    try {
      await api.cancelJoin();
    } catch (e) {
      this.#fail(e);
    }
  }

  async #enter(go: (output: string | null) => Promise<api.Joined>, hosting: boolean) {
    if (this.phase !== "lobby") return;
    if (!this.name.trim()) {
      this.lobbyError = "Enter a name first.";
      return;
    }
    this.lobbyError = "";
    this.lobbyNotice = "";
    this.lobbyDetail = "";
    this.knockAgain = false;
    this.joining = !hosting;
    this.#lastJoin = hosting ? null : go;
    this.#reset();
    this.phase = "connecting";
    const seq = ++this.#joinSeq;
    try {
      await this.refreshOutputs();
      const out = this.output;
      const joined = await go(out);
      if (seq !== this.#joinSeq || this.phase !== "connecting") {
        // A Cancel that lost the race to the host's welcome: the room opened after the user went
        // back. No other join can be under way then, because Rust refuses one while in a room.
        void api.leaveRoom().catch(this.#fail);
        return;
      }
      this.#openRoom(joined);
      // Settings stays open while connecting, so the output may have changed since.
      if (this.output !== out) void api.setOutput(this.output).catch(this.#fail);
      // The room took the name, so it is valid: the lobby offers it next time.
      const name = this.name.trim();
      if (name !== this.settings.name) void this.saveSettings({ name }, false);
      // No invite exists yet, so nobody sees the room open before it changes mode.
      const mode = hosting ? hostIntent(this.settings) : null;
      if (mode) void this.intent(mode);
    } catch (e) {
      if (seq === this.#joinSeq && this.phase === "connecting") {
        this.phase = "lobby";
        this.knocking = null;
        this.lobbyError = errText(e);
        this.knockAgain = e instanceof api.JoinError && e.knockAgain;
        // The pasted ticket stays in memory only while Knock again can use it.
        if (!this.knockAgain) this.#lastJoin = null;
      }
    }
  }

  #openRoom(joined: api.Joined) {
    this.#rooms++;
    // Rust forgets pending invites once the app is in a room. Its next view is no older.
    clearTimeout(this.#lapseTimer);
    this.inbox = { ...EMPTY_INBOX, version: this.inbox.version };
    this.knocking = null;
    this.knockAgain = false;
    this.linkSettings = { ...DEFAULT_LINK_SETTINGS };
    this.phase = "room";
    this.#lastJoin = null;
    const room = this.#rooms;
    // A page that reloaded missed the gate's last event. An event that comes first is newer.
    const events = this.#gateEvents;
    api.inviteGate().then((g) => {
      if (this.#rooms === room && this.phase === "room" && this.#gateEvents === events) this.#setGate(g);
    }, this.#fail);
    this.#onState(joined.room);
    this.#timers = [setInterval(() => void this.#pollStats(), 1000), setInterval(() => void this.#pollDiscord(), 5000)];
    void this.refreshOutputs();
  }

  /** Who the room continues with when this member leaves as host, else null. */
  get continuesWith(): string | null {
    const v = this.view;
    if (!v || v.me !== v.host || v.nextHost === null) return null;
    return findMember(v, v.nextHost)?.name ?? null;
  }

  async leave(endForEveryone = false) {
    if (this.leaving) return;
    const next = endForEveryone ? null : this.continuesWith;
    this.leaving = true;
    try {
      await api.leaveRoom(endForEveryone);
    } catch (e) {
      this.#fail(e);
    } finally {
      this.leaving = false;
    }
    this.#toLobby(next === null ? "" : `You left. The room continues with ${iso(next)}.`);
  }

  #toLobby(notice: string, detail = "") {
    this.#reset();
    this.#lovesSent = "";
    this.#cheers.clear();
    this.phase = "lobby";
    this.lobbyNotice = notice;
    this.lobbyDetail = detail;
    // A link opened during the room waited for this.
    void this.#loadInbox();
    void this.loadRecent();
  }

  #reset() {
    this.#timers.forEach(clearInterval);
    this.#timers = [];
    this.#prev = null;
    this.view = null;
    this.#ends = NO_ENDS;
    this.#endSpotlight();
    this.shareSheet = false;
    this.sequencerOpen = false;
    this.progress = {};
    this.#fetchSeq++;
    this.fetching = null;
    this.linkError = "";
    this.#added.clear();
    this.gate = EMPTY_GATE;
    this.cards = [];
    this.inviteFriends = null;
    clearTimeout(this.#cardTimer);
    this.invitePanel = false;
    this.inviteFriendsOpen = false;
    this.reconnecting = false;
    this.#seatLevels.clear();
    this.seatDraft = {};
    this.shares = [];
    this.handoff = {};
    this.handoffExplain = false;
    this.songs = {};
    this.showPlaying = {};
    this.#setPress(null);
    this.inPps = this.outPps = this.underruns = 0;
    this.drops = ZERO_DROPS;
    this.streamPps = {};
    clearTimeout(this.#boardTimer);
    this.board = EMPTY_BOARD;
    this.bubbleSaid = this.stageSaid = this.sayError = "";
    this.chat = [];
    this.unread = 0;
    this.chatOpen = false;
    this.busy = [];
    this.latency = [];
    this.hearing = { kind: "idle" };
    this.network = null;
    this.away = {};
    this.#heardAt = null;
    this.#limits = FRESH_LIMITS;
  }

  /** Takes each bubble and reaction off the board when its time is up. */
  #armBoard() {
    clearTimeout(this.#boardTimer);
    const next = nextExpiry(this.board);
    if (next === null) return;
    this.#boardTimer = setTimeout(() => {
      this.board = expire(this.board, performance.now());
      this.#armBoard();
    }, Math.max(0, next - performance.now()) + 20);
  }

  /** Has your alien say `text` with `feeling`. False, with the reason in `sayError`, when it
   * cannot yet. */
  async say(text: string, feeling: FeelingName = "plain"): Promise<boolean> {
    const now = performance.now();
    if (!wordsOk(text)) {
      this.sayError = `Say 1 to ${MAX_WORDS} characters.`;
      return false;
    }
    const wait = typedWait(this.#limits, now);
    if (wait > 0) {
      this.sayError = `Wait ${Math.ceil(wait / 1000)} s to say more.`;
      return false;
    }
    const before = this.#limits;
    this.#limits = typed(before, now);
    this.sayError = "";
    try {
      await api.say(text, feeling);
      return true;
    } catch (e) {
      // Nothing reached the host, so nothing was used up.
      this.#limits = before;
      this.#fail(e);
      return false;
    }
  }

  /** Pops `reaction` over your alien. False, with the reason in `sayError`, when it cannot yet, or
   * when the host speaks a protocol too old to show it: that one uses up no reaction. */
  async react(reaction: ReactionName): Promise<boolean> {
    const cant = this.view && hostCantShow(reaction, this.view.hostSpeaks);
    if (cant) {
      this.sayError = cant;
      return false;
    }
    const now = performance.now();
    const next = reacted(this.#limits, now);
    if (!next) {
      this.sayError = `Wait ${Math.ceil(reactWait(this.#limits, now) / 1000)} s to react again.`;
      return false;
    }
    const before = this.#limits;
    this.#limits = next;
    this.sayError = "";
    try {
      await api.react(reaction);
      return true;
    } catch (e) {
      this.#limits = before;
      this.#fail(e);
      return false;
    }
  }

  #onState(v: RoomView) {
    if (this.phase === "lobby" || (this.view && older(v, this.view))) return;
    const prev = this.view;
    this.view = v;
    this.viewAt = performance.now();
    const mine = findMember(v, v.me)?.sources;
    const turn = turnToast(prev?.turns, v.turns, v.me, v.stage, (id) => mine?.find((s) => s.id === id)?.label ?? null);
    if (turn) this.toast(turn, "info");
    const reset = resetToast(prev?.turns, v.turns, v.me, v.host);
    if (reset) this.toast(reset, "info");
    // Once per empty spell in Open mode; a stage someone took, or another mode, ends the offer.
    if (spotlightFreed(prev, v, this.#ends)) this.#spotlight();
    else if (v.stage || v.mode.kind !== "open") this.#endSpotlight();
    // A kicked member's index goes to the next who joins, so forget it once the kick has landed.
    const kicked = this.#ends.kicked;
    if (kicked !== null && !v.members.some((m) => m.idx === kicked)) this.#ends = { ...this.#ends, kicked: null };
    if (this.sequencerOpen && v.mode.kind !== "roundRobin") this.sequencerOpen = false;
    // The mode was locked under my open sequencer.
    if (this.sequencerOpen && !this.canChangeMode) {
      this.sequencerOpen = false;
      this.toast("Only the host can change the mode.", "info");
    }
    this.#syncShares(v);
    this.#multiNotices(prev, v);
    for (const [k, level] of Object.entries(this.seatDraft)) {
      if (!this.#dragging.has(k) && v.seats.find((s) => keyOf(s.key.member, s.key.source) === k)?.level === level) delete this.seatDraft[k];
    }
  }

  #syncShares(v: RoomView) {
    syncShares(this, (findMember(v, v.me)?.sources ?? []).filter((s) => s.id !== QUEUE_SOURCE));
  }
  #record(id: number): MyShare {
    let r = this.shares.find((x) => x.id === id);
    if (!r) this.shares.push((r = { id, label: `Source ${id}`, kind: "device", state: "live", reason: "" }));
    return r;
  }
  /** A share the user or the engine stopped. The room view tells whether it is still listed. */
  #settle(r: MyShare, reason: string) {
    settleShare(this, r, reason, !!findMember(this.view, this.view?.me ?? -1)?.sources.some((s) => s.id === r.id));
  }

  async #pollStats() {
    let s: api.Stats;
    try {
      s = await api.stats();
    } catch {
      return; // a missed poll only freezes the numbers for a second
    }
    if (this.phase !== "room") return;
    const now = performance.now();
    const prev = this.#prev;
    const dt = prev ? (now - prev.t) / 1000 : 0;
    const rate = (cur: number, old: number | undefined) => (dt > 0 && old !== undefined ? Math.max(0, (cur - old) / dt) : 0);
    this.inPps = rate(s.packetsReceived, prev?.s.packetsReceived);
    this.outPps = rate(s.packetsSent, prev?.s.packetsSent);
    this.streamPps = Object.fromEntries(
      s.streams.map((x) => [keyOf(x.member, x.source), rate(x.received, prev?.s.streams.find((p) => p.member === x.member && p.source === x.source)?.received)]),
    );
    this.underruns = s.underruns;
    this.drops = s.drops;
    this.#prev = { t: now, s };
  }
  async #pollDiscord() {
    try {
      this.discord = await api.discordShare();
    } catch {
      /* keep the last known flag */
    }
  }

  /** Something other than a card moved the cards: a click in the next moment is not aimed at them. */
  cardsMoved() {
    this.#cardsAt = Date.now();
  }
  #setGate(g: GateUi) {
    // The line under the cards takes its height from their list, and a list scrolled to its end moves with that.
    if (g.crowdedOut !== this.gate.crowdedOut) this.cardsMoved();
    this.gate = g;
    this.#settleCards();
  }
  /** Lays the cards out again, and once more when a placeholder's moment is up. */
  #settleCards() {
    const now = Date.now();
    const next = settleCards(this.cards, this.gate.knocks, now);
    const changed = next.length !== this.cards.length || next.some((s, i) => s.id !== this.cards[i].id || (s.knock === null) !== (this.cards[i].knock === null));
    this.cards = next;
    if (changed) this.#cardsAt = now;
    clearTimeout(this.#cardTimer);
    const wait = nextSettle(next, now);
    if (wait !== null) this.#cardTimer = setTimeout(() => this.#settleCards(), wait + 10);
  }

  /** The one place that says which invite cards show, so every change to them holds off a click.
   * It looks again when the next invite runs out. */
  #settleFriendInvites() {
    const now = Date.now();
    const { cards, moved, waitMs } = settleFriendCards(this.#heardInvites, this.friendInvites, now);
    this.friendInvites = cards;
    if (moved) this.#friendInvitesAt = now;
    clearTimeout(this.#friendInviteTimer);
    if (waitMs !== null) this.#friendInviteTimer = setTimeout(() => this.#settleFriendInvites(), waitMs);
  }

  /** **Copy invite link**, **New link** and the panel's copy buttons. Rust writes the link to
   * the clipboard; the toast says when it expires and who may use it. */
  async copyInvite(fresh = false, discord = false) {
    try {
      const c = await api.copyInvite($state.snapshot(this.linkSettings), fresh, discord);
      this.toast(copiedText(c, clock), "info");
    } catch (e) {
      this.#fail(e);
    }
  }
  async copyInviteAgain(id: number, discord = false) {
    try {
      this.toast(copiedText(await api.copyInviteAgain(id, discord), clock), "info");
    } catch (e) {
      this.#fail(e);
    }
  }
  revokeInvite = (id: number) => api.revokeInvite(id).catch(this.#fail);
  revokeAllInvites = () => api.revokeAllInvites().catch(this.#fail);
  setInviteApproval = (id: number, approval: boolean) => api.setInviteApproval(id, approval).catch(this.#fail);
  async forgetKnown() {
    try {
      await api.forgetKnown();
      this.toast("AudioMosh forgot every device you let in. They will ask again.", "info");
    } catch (e) {
      this.#fail(e);
    }
  }
  /** Card buttons ignore clicks for a moment after the cards change, so nothing swaps under the
   * pointer. Each names its knock's id, so a knock that was replaced is never let in by it. */
  admitKnock(id: number) {
    if (tooSoon(this.#cardsAt, Date.now())) return;
    void api.admitKnock(id).catch(this.#fail);
  }
  denyKnock(id: number) {
    if (tooSoon(this.#cardsAt, Date.now())) return;
    void api.denyKnock(id).catch(this.#fail);
  }
  turnOffKnockLink(invite: number) {
    if (tooSoon(this.#cardsAt, Date.now())) return;
    void this.revokeInvite(invite);
  }

  async intent(i: Intent) {
    if (i.kind === "skip" || i.kind === "removeQueued") this.#ends = { ...this.#ends, entry: i.id };
    try {
      await api.roomIntent(i);
    } catch (e) {
      this.refusals++;
      this.#fail(e);
    }
  }
  setMode(mode: ModeKind) {
    const cur = this.view?.mode;
    // Setting the current mode again would restart the turn for everyone.
    if (cur?.kind === mode && (cur.kind !== "roundRobin" || this.view?.turns)) return Promise.resolve();
    return this.intent(mode === "roundRobin" ? { kind: "setTurns", rule: hostRule(this.settings) } : { kind: "setMode", mode });
  }
  get canChangeMode() {
    return !!this.view && canChangeMode(this.view);
  }
  setModeLock(locked: boolean) {
    return this.intent({ kind: "setModeLock", locked });
  }
  /** Round robin plays `rule`. In round robin it plays from the next round. Returns why
   * the room refused it, for the sequencer to show, or null once it took it. */
  async setTurns(rule: Rule): Promise<string | null> {
    try {
      await api.roomIntent({ kind: "setTurns", rule });
      return null;
    } catch (e) {
      return errText(e);
    }
  }
  /** The member on turn, or the host, ends the turn now. */
  passTurn() {
    return this.intent({ kind: "passTurn" });
  }
  takeStage = (m: number, s: number) => this.intent({ kind: "takeStage", member: m, source: s });

  /** Presses `action` on the live share on stage, one press at a time. The bar shows it waiting
   * until the room answers: a tick when it went through, a toast with the reason when not. */
  async pressKey(key: KeyView, action: MediaKey) {
    if (this.press?.state === "waiting") return;
    const p = started(key, action, performance.now());
    this.#setPress(p);
    try {
      await api.pressKey(key, action);
    } catch (e) {
      if (this.press === p) this.#setPress(null);
      this.#fail(e);
    }
  }

  /** Sets the press and wakes when it is due to change: a tick ends, or a wait gives up. */
  #setPress(p: Press | null) {
    this.press = p;
    clearTimeout(this.#pressTimer);
    if (!p) return;
    const due = p.at + (p.state === "waiting" ? PRESS_WAIT_MS : DONE_MS) - performance.now();
    this.#pressTimer = setTimeout(() => {
      const s = settled(this.press, performance.now());
      this.#setPress(s.press);
      if (s.message) this.toast(s.message);
    }, Math.max(0, due));
  }

  #spotlight() {
    // The name follows what a press would do now, as claimStage decides at the press.
    const aria = () => (this.view ? claimLabel(claimFor(this.view)) : "Take the stage");
    this.toast("The spotlight's free 🎤", "spotlight", { label: "Take the stage", aria, run: () => this.claimStage() });
  }
  #endSpotlight() {
    this.#endOffers("spotlight");
  }

  /** Takes the stage with my first live share, else my queue, else opens the Share sheet. */
  claimStage() {
    const v = this.view;
    if (!v) return;
    const c = claimFor(v);
    if (c.kind === "share") void this.takeStage(v.me, c.source);
    else if (c.kind === "queue") void this.takeStage(v.me, QUEUE_SOURCE);
    else this.shareSheet = true;
  }
  /** Host only: gives the room to `member` and stays in it. Resolves false, after a toast, when the host refused or the call failed. */
  async transferHost(member: number): Promise<boolean> {
    try {
      await api.transferHost(member);
      return true;
    } catch (e) {
      this.#fail(e);
      return false;
    }
  }
  /** Host only: who takes over when the host leaves. Null goes back to join order. */
  setHeir = (member: number | null) => this.intent({ kind: "setHeir", member });
  vote(m: number, s: number) {
    const mine = findMember(this.view, this.view?.me ?? -1)?.vote;
    return this.intent({ kind: "vote", key: sameKey(mine, m, s) ? null : { member: m, source: s } });
  }
  async kick(member: number) {
    this.#ends = { ...this.#ends, kicked: member };
    try {
      await api.kick(member);
    } catch (e) {
      // The member stays, so a stage they empty later is not this window's doing.
      if (this.#ends.kicked === member) this.#ends = { ...this.#ends, kicked: null };
      this.#fail(e);
    }
  }

  /** Takes the seat the join offer names, for the button on the free-seat strip and the toast. */
  joinStage() {
    const v = this.view;
    const offer = v && joinOffer(v);
    if (v && offer) void this.takeStage(v.me, offer.source);
  }
  /** Gives up the seat `k` holds: its member's own, or any seat for the host. */
  leaveStage = (k: KeyView) => {
    if (k.member === this.view?.me) this.#gaveUp = k;
    return this.intent({ kind: "leaveStage", member: k.member, source: k.source });
  };
  #gaveUp: KeyView | null = null;

  /** A seat's level while its slider moves, by `keyOf`. The slider shows it until the room's own
   * level catches up. */
  seatDraft = $state<Record<string, number>>({});
  #dragging = new Set<string>();
  #seatLevels = new Map<string, Throttled<number>>();
  #seatLevel(k: KeyView): Throttled<number> {
    const id = keyOf(k.member, k.source);
    let t = this.#seatLevels.get(id);
    if (!t) {
      t = throttle((level) => void this.intent({ kind: "setSeatLevel", member: k.member, source: k.source, level }), SEAT_LEVEL_MS);
      this.#seatLevels.set(id, t);
    }
    return t;
  }
  /** The slider of seat `k` moved: the host hears it at most every 100 ms. */
  dragSeatLevel(k: KeyView, level: number) {
    const id = keyOf(k.member, k.source);
    this.#dragging.add(id);
    this.seatDraft[id] = level;
    this.#seatLevel(k).push(level);
  }
  /** The slider of seat `k` was let go, or a key moved it: the host hears the final level. */
  releaseSeatLevel(k: KeyView, level: number) {
    const id = keyOf(k.member, k.source);
    this.#dragging.delete(id);
    this.seatDraft[id] = level;
    this.#seatLevel(k).release(level);
    setTimeout(() => {
      if (!this.#dragging.has(id) && this.seatDraft[id] === level) delete this.seatDraft[id];
    }, SEAT_LEVEL_ECHO_MS);
  }

  #stageLevel = throttle((level: number) => void this.#saveOne({ stageLevel: level }, () => api.setStageLevel(level)), SEAT_LEVEL_MS);
  /** My level for the stage moved, in any mode. It plays here at once, within the throttle, and is saved. */
  dragStageLevel = (level: number) => this.#stageLevel.push(level);
  releaseStageLevel = (level: number) => this.#stageLevel.release(level);
  #nudge = throttle((ms: number) => void this.#saveOne({ nudgeMs: ms }, () => api.setNudge(ms)), SEAT_LEVEL_MS);
  /** The Nudge slider moved, or was let go. It applies and saves as the stage level does. */
  nudge = (ms: number, released: boolean) => (released ? this.#nudge.release(ms) : this.#nudge.push(ms));
  /** Saves `patch` with a command of its own. */
  #saveOne(patch: Partial<Settings>, send: () => Promise<void>) {
    return this.#write(patch, async () => {
      try {
        await send();
        this.#saved = { ...this.#saved, ...patch };
      } catch (e) {
        this.#fail(e);
      }
    });
  }

  #multiNotices(prev: RoomView | null, v: RoomView) {
    const off = takenOff(prev, v, this.#gaveUp);
    if (off) {
      const what = off.source === QUEUE_SOURCE ? "queue" : (findMember(v, v.me)?.sources.find((s) => s.id === off.source)?.label ?? "share");
      this.toast(`${iso(findMember(v, v.host)?.name ?? "The host")} took your ${what} off the stage.`, "info");
    }
    if (!v.seats.some((s) => s.key.member === v.me)) this.#gaveUp = null;
    const moves = seatMoves(prev, v, off);
    const said = (view: RoomView, idx: number, did: "joined" | "left") => `${idx === v.me ? "You" : iso(findMember(view, idx)?.name ?? "Someone")} ${did} the stage.`;
    const lines = [...moves.joined.map((m) => said(v, m, "joined")), ...moves.left.map((m) => said(prev ?? v, m, "left"))];
    if (lines.length) this.stageSaid = relive(this.stageSaid, lines.join(" "));
    const notice = multiNotice(prev, v);
    if (notice) {
      this.#endOffers("join");
      const { offer } = notice;
      if (!offer) this.toast(notice.text, "info");
      else {
        const aria = () => `Join the stage with ${(this.view && joinOffer(this.view)?.label) ?? offer.label}`;
        this.toast(notice.text, "join", { label: `Join with ${offer.label}`, aria, run: () => this.joinStage() });
      }
    }
    if (!joinOffer(v)) this.#endOffers("join");
  }
  #endOffers(kind: "join" | "spotlight") {
    if (this.toasts.some((t) => t.kind === kind)) this.toasts = this.toasts.filter((t) => t.kind !== kind);
  }

  /** I hear the stream at my stage level alone: the one on stage, in a mode with one stage. A
   * seat in Multi plays at its seat level times my stage level, which Your level sets there. */
  heard(m: number, s: number): boolean {
    const v = this.view;
    return !!v && v.mode.kind !== "multi" && m !== v.me && sameKey(v.stage, m, s);
  }

  /** `silencing`: for the silencing test, not for a share. */
  async loadApps(silencing = false) {
    this.appsLoading = true;
    this.appsError = "";
    try {
      const seen = new Set<string>();
      this.apps = (await api.listApps(silencing)).filter((a) => !seen.has(a.name) && !!seen.add(a.name));
    } catch (e) {
      this.apps = [];
      this.appsError = errText(e);
    } finally {
      this.appsLoading = false;
    }
  }
  async loadInputs() {
    try {
      this.inputDevices = await api.listInputDevices();
      this.inputsError = "";
    } catch (e) {
      this.inputDevices = [];
      this.inputsError = errText(e);
    }
  }
  async addFiles() {
    let picked: string[] | null;
    try {
      picked = await open({
        multiple: true,
        directory: false,
        title: "Add songs to the queue",
        filters: [{ name: "Audio", extensions: AUDIO_EXTENSIONS }],
      });
    } catch (e) {
      this.#fail(e);
      return;
    }
    if (picked?.length) await this.enqueueFiles(picked);
  }
  async enqueueFiles(paths: string[]) {
    if (this.adding) {
      this.toast("Still adding the last files. Try again in a moment.", "info");
      return;
    }
    this.adding = true;
    const room = this.#rooms;
    try {
      const failed = await api.enqueueFiles(paths);
      // After a Leave the rest come back as not added; that is no news in the lobby or a new room.
      if (this.#rooms !== room || this.phase !== "room") return;
      for (const line of failed.slice(0, 2)) this.toast(line);
      if (failed.length > 2) this.toast(`${failed.length - 2} more files could not be added.`);
    } catch (e) {
      this.#fail(e);
    } finally {
      this.adding = false;
    }
  }
  /** What the hand-off allows for a share spec, or null for one with no app to pause or mute. */
  handoffFor(kind: ShareSpec["kind"] | SourceKind): HandoffSupport | null {
    const s = this.handoffSupport;
    if (!s) return null;
    if (kind === "apps") return s.apps;
    if (kind === "everything" || kind === "system") return s.everything;
    return null;
  }
  /** `show` is "Show what's playing": the share sheet always says for an app share or
   * "Everything", and passes null for a share with no player. */
  async startShare(spec: ShareSpec, label: string, policy: HandoffPolicy | null, show: boolean | null) {
    const id = await api.share(spec, label, policy, show);
    const support = this.handoffFor(spec.kind);
    if (support) this.handoff[id] = { policy: policy ?? support.default, held: "nothing" };
    if (show !== null) this.showPlaying[id] = show;
  }
  async setShowPlaying(id: number, show: boolean) {
    if (!(id in this.showPlaying)) return;
    const prev = this.showPlaying[id];
    this.showPlaying[id] = show;
    try {
      await api.setShowPlaying(id, show);
    } catch (e) {
      if (id in this.showPlaying) this.showPlaying[id] = prev;
      this.#fail(e);
    }
  }
  /** What a share plays, if the room shows a song for it. */
  songFor(k: KeyView | null | undefined): SongView | undefined {
    return k ? this.songs[keyOf(k.member, k.source)] : undefined;
  }
  /** How far a share has played, if the room shows it. */
  progressFor(k: KeyView): Heard | undefined {
    return this.progress[keyOf(k.member, k.source)];
  }
  /** Moves my track on stage to `atMs` of heard time. The line jumps there at once; the room's
   * progress follows. */
  async seek(k: KeyView, atMs: number) {
    const id = keyOf(k.member, k.source);
    const h = this.progress[id];
    const moved = h && { ...h, atMs, since: performance.now() };
    if (moved) this.progress[id] = moved;
    try {
      await api.seekQueue(atMs);
    } catch (e) {
      // The line goes back, unless the room's progress replaced it meanwhile.
      if (moved && this.progress[id]?.since === moved.since) this.progress[id] = h;
      this.#fail(e);
    }
  }
  async setHandoff(id: number, policy: HandoffPolicy) {
    const h = this.handoff[id];
    if (!h) return;
    const prev = h.policy;
    h.policy = policy;
    try {
      await api.setHandoff(id, policy);
    } catch (e) {
      h.policy = prev;
      this.#fail(e);
    }
  }
  dismissHandoffExplain() {
    this.handoffExplain = false;
    this.handoffExplained = true;
    localStorage.setItem(HANDOFF_EXPLAINED_KEY, "1");
  }
  /** Resolves true once the link is queued. */
  enqueueUrl(url: string): Promise<boolean> {
    return this.#fetch(() => api.enqueueUrl(url));
  }
  /** Queues a favorite's own link. It shares the paste box's progress, Cancel and answer, so one
   * link downloads at a time. Resolves true once it is queued. */
  queueFavorite(key: string): Promise<boolean> {
    return this.#fetch(() => api.queueFavorite(key));
  }
  async #fetch(run: () => Promise<string>): Promise<boolean> {
    if (this.fetching) return false;
    const seq = ++this.#fetchSeq;
    this.fetching = { title: null, bytes: 0 };
    this.linkError = "";
    this.#added.clear();
    try {
      const title = await run();
      if (seq !== this.#fetchSeq) return false;
      this.#added.show(title);
      return true;
    } catch (e) {
      if (seq === this.#fetchSeq && this.#cancelled !== seq) {
        this.linkError = errText(e);
      }
      return false;
    } finally {
      if (seq === this.#fetchSeq) this.fetching = null;
    }
  }
  async cancelUrl() {
    this.#cancelled = this.#fetchSeq;
    try {
      await api.cancelUrl();
    } catch (e) {
      this.#fail(e);
    }
  }
  async stopShare(id: number) {
    try {
      await api.stopShare(id);
    } catch (e) {
      this.#fail(e);
      return;
    }
    this.#settle(this.#record(id), "by you");
  }
}

export const store = new RoomStore();
