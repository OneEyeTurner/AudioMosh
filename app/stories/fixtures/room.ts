// Builders for what Rust sends about a room. They are typed with the app's own views, so
// svelte-check fails when a view changes. Every name here is made up.
import type { MemberView, ModeView, NowPlayingView, QueueView, Resumed, RoomView, SeatView, SongView, SourceView, TurnsView } from "../../src/lib/api";
import { OPTIONS, type Avatar } from "../../src/lib/avatar";
import { DEFAULT_TEMPERAMENT, DEFAULT_TINT } from "../../src/lib/feelings";
import { encode, fromOld } from "../../src/lib/look";
import { encode as encodeSaucer, fromAlien, fromOld as saucerFromOld } from "../../src/lib/saucer";
import { QUEUE_SOURCE, sameKey } from "../../src/lib/util";

/** The `n`th made-up alien: each option list steps at its own rate, so neighbors differ. */
export function avatar(n: number): Avatar {
  return Object.fromEntries(Object.entries(OPTIONS).map(([k, list], i) => [k, list[(n * (i + 1) + i) % list.length]])) as Avatar;
}

export const look = (n: number): number[] => encode(fromOld(avatar(n)));

export function member(idx: number, name: string, sources: SourceView[] = [], over: Partial<MemberView> = {}): MemberView {
  const alien = avatar(idx + 1);
  const saucer = fromAlien(alien);
  return {
    idx,
    name,
    peerShort: `peer-${idx}`,
    sources,
    vote: null,
    away: false,
    avatar: alien,
    look: look(idx + 1),
    lovesCurrent: false,
    verified: false,
    temperament: DEFAULT_TEMPERAMENT,
    tint: DEFAULT_TINT,
    stageMark: "ring",
    saucer,
    saucerLook: encodeSaucer(saucerFromOld(saucer)),
    laser: { kind: 0, impact: 0 },
    ...over,
  };
}

const queueSource: SourceView = { id: QUEUE_SOURCE, label: "Queue", kind: "file" };

/** Ada hosts. Bix and Cleo have songs queued, and Dot shares everything on their computer. */
export function members(): MemberView[] {
  return [
    member(0, "Ada", [{ id: 0, label: "Spotify", kind: "apps" }, queueSource]),
    member(1, "Bix", [{ id: 0, label: "Firefox", kind: "apps" }, queueSource]),
    member(2, "Cleo", [queueSource]),
    member(3, "Dot", [{ id: 0, label: "Everything", kind: "system" }]),
  ];
}

const plain = { speed: 100, pitch: null, bassDb: 0, reverb: 0 };

function entry(id: number, owner: number, title: string, durationMs: number): QueueView {
  return { id, owner, title, durationMs, repeat: { kind: "off" }, effects: plain, keepKey: null };
}

export function queue(): QueueView[] {
  return [
    entry(1, 1, "Paper Lanterns - The Velvet Orbit", 214_000),
    entry(2, 2, "Slow Tide - Marrow & Finch", 187_000),
    entry(3, 0, "Night Bus Home - Juniper Static", 242_000),
    entry(4, 1, "Glass Orchard - The Velvet Orbit", 199_000),
  ];
}

/** The seat `member` holds with `source`, as `me` sees it. */
export function seat(room: Pick<RoomView, "me" | "host" | "members" | "queue" | "mode">, owner: number, source: number): SeatView {
  const mine = owner === room.me;
  const hosting = room.me === room.host;
  const queued = source === QUEUE_SOURCE ? (room.queue.find((e) => e.owner === owner) ?? null) : null;
  const shared = room.members.find((m) => m.idx === owner)?.sources.find((s) => s.id === source);
  const multi = room.mode.kind === "multi";
  return {
    key: { member: owner, source },
    kind: queued ? "queued" : "live",
    role: mine ? "owner" : hosting ? "host" : "guest",
    title: queued?.title ?? shared?.label ?? "",
    sourceKind: shared?.kind ?? "file",
    entry: queued?.id ?? null,
    play: 1,
    durationMs: queued?.durationMs ?? null,
    repeat: { kind: "off" },
    effects: plain,
    can: {
      skip: !!queued && (mine || hosting),
      volume: !mine,
      repeat: !!queued && (mine || hosting),
      effects: !!queued && (mine || hosting),
      seek: !!queued && mine,
      next: !queued && (mine || hosting),
      previous: !queued && (mine || hosting),
      playPause: !queued && (mine || hosting),
    },
    level: multi ? 80 : 100,
    setBy: null,
    canLeave: multi && (mine || hosting),
  };
}

export interface RoomSpec {
  mode?: ModeView;
  /** Which member this screen is. 0 hosts. */
  me?: number;
  /** `[member, source]` per seat, first seat first. */
  stage?: [number, number][];
  members?: MemberView[];
  queue?: QueueView[];
  over?: Partial<RoomView>;
}

export function room({ mode = { kind: "open" }, me = 0, stage = [[1, 0]], members: who = members(), queue: songs = queue(), over = {} }: RoomSpec = {}): RoomView {
  const base = { me, host: 0, mode, members: who, queue: songs };
  const seats = stage.map(([m, s]) => seat(base, m, s));
  const first: NowPlayingView | null = seats[0] ?? null;
  return {
    ...base,
    nextHost: 1,
    heir: null,
    term: 1,
    epoch: 1,
    stage: first?.key ?? null,
    nowPlaying: first,
    seats,
    stageLink: null,
    modeLocked: false,
    modeBy: null,
    hostSpeaks: 38,
    turns: null,
    queueNext: null,
    ...over,
  };
}

/** Two rounds in, on Bix's turn. */
export function turns(who: MemberView[] = members()): TurnsView {
  const order = who.map((m) => m.idx);
  const played = order.map((m) => ({ member: m, slots: 1, marks: [] }));
  return {
    rule: { blocks: order.map((m) => ({ member: m, slots: 1 })), follows: "inTurn", shuffle: false, each: 1, slot: { kind: "song" }, longSongMs: 600_000 },
    next: null,
    round: 2,
    now: played,
    at: 1,
    past: [order.map((m) => ({ member: m, slots: 1, marks: ["ended" as const] }))],
    order,
    onStage: 1,
    nextKey: { member: 2, source: QUEUE_SOURCE },
    marked: 0,
    slotsLeft: 1,
    phase: "playing",
    turnTimeMs: null,
    timeLeftMs: null,
  };
}

const COVER = `data:image/svg+xml,${encodeURIComponent(
  `<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="#1e1b4b"/><circle cx="70" cy="80" r="62" fill="#f97316"/><circle cx="135" cy="130" r="55" fill="#0ea5e9"/></svg>`,
)}`;

/** What `current_room` answers: the room, and what its live shares play. */
export function resumed(view: RoomView, art: string | null = COVER): Resumed {
  const songs: SongView[] = view.seats
    .filter((s) => s.kind === "live")
    .map((s) => ({ ...s.key, title: "Halcyon Drive", artist: "Saltwater Arcade", art, paused: false }));
  const mine = view.members.find((m) => m.idx === view.me)?.sources.filter((s) => s.kind === "apps") ?? [];
  const onStage = view.seats.some((s) => mine.some((x) => sameKey(s.key, view.me, x.id)));
  return {
    room: view,
    handoff: mine.map((s) => ({ source: s.id, policy: "pause", held: onStage || !view.stage ? "nothing" : "paused" })),
    showPlaying: mine.map((s) => ({ source: s.id, show: true })),
    playing: songs,
    progress: songs.map((s) => ({ member: s.member, source: s.source, atMs: 71_000, lengthMs: 215_000, paused: false })),
    hearing: { kind: "idle" },
  };
}
