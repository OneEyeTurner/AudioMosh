// The "Ready to play" rows as pure rules over the room view: which sources get a row, the mode's
// mark on each, its state and its play button. No imports, so `node --test` runs it as is. The
// rules mirror `crates/mosh-core/src/room.rs`; `ReadyList.svelte` only draws what this returns.

/** The reserved source a member's queue plays on. */
const QUEUE_SOURCE = 255;

export interface Key { member: number; source: number }
export interface ReadyView {
  me: number;
  mode: { kind: string; turnMs?: number };
  stage: Key | null;
  members: { idx: number; name: string; away: boolean; vote: Key | null; sources: { id: number; label: string }[] }[];
  queue: { id: number; owner: number }[];
}

/** What the mode adds to a row: Elected's votes, Round robin's turn, Queue mode's place. */
export type Mark = { kind: "votes"; n: number } | { kind: "turn"; n: number } | { kind: "place"; n: number } | null;
/** A share is Live unless it holds the stage or is next. A paused song is shown from the song itself. */
export type State = "stage" | "next" | "live" | null;
/** The row's one mode button. `name` is its accessible name and `title` its tooltip. */
export type Play =
  | { kind: "take"; disabled: boolean; name: string; title: string }
  | { kind: "vote"; pressed: boolean; disabled: boolean; name: string; title: string }
  | null;
/** A queue's song, by queue entry id. Its place is its turn in the room's queue in Queue mode, and in
 * its owner's queue otherwise. */
export interface Track { id: number; place: number }
export interface Row {
  member: number;
  source: number;
  queue: boolean;
  mark: Mark;
  state: State;
  play: Play;
  /** Solo is offered: a source of someone else's that is published, so there is a stream to hear. */
  solo: boolean;
  /** A queue row's songs in order. Empty for a share. */
  tracks: Track[];
}

const same = (a: Key | null | undefined, m: number, s: number) => !!a && a.member === m && a.source === s;

/** Whether a member's queue is their own and plays when it holds the stage. Mirrors
 * `RoomState::current_track`, where Round robin plays no queue. */
const personal = (mode: string) => mode === "open" || mode === "elected";

/** Each member with a live share, in member order, with the source that takes their turn: the lowest
 * share that is not the queue. A member who is away is left out. Mirrors `rr_next`'s candidates. */
function rotation(v: ReadyView): Key[] {
  const out: Key[] = [];
  for (const m of [...v.members].sort((a, b) => a.idx - b.idx)) {
    if (m.away) continue;
    const ids = m.sources.map((s) => s.id).filter((id) => id !== QUEUE_SOURCE);
    if (ids.length) out.push({ member: m.idx, source: Math.min(...ids) });
  }
  return out;
}

/** The row that takes the stage next, if any. Round robin: the turn after the stage's member,
 * wrapping, as `rr_next` picks it. Queue mode: the owner of the second entry, whose queue plays
 * once the head ends, as `queue_stage` follows the queue's head. Nothing when that is the row
 * already on stage. */
function nextKey(v: ReadyView): Key | null {
  let next: Key | null = null;
  if (v.mode.kind === "roundRobin" && v.stage) {
    const turns = rotation(v);
    const after = v.stage.member;
    next = turns.find((k) => k.member > after) ?? turns[0] ?? null;
  } else if (v.mode.kind === "queue") {
    const e = v.queue[1];
    next = e ? { member: e.owner, source: QUEUE_SOURCE } : null;
  }
  return next && !same(v.stage, next.member, next.source) ? next : null;
}

export function readyRows(v: ReadyView): Row[] {
  const mode = v.mode.kind;
  const turns = mode === "roundRobin" ? rotation(v) : [];
  const next = nextKey(v);
  const rows: Row[] = [];
  for (const m of v.members) {
    const mine = m.idx === v.me;
    const published = (id: number) => m.sources.some((s) => s.id === id);
    const sources = m.sources.filter((s) => s.id !== QUEUE_SOURCE).map((s) => ({ id: s.id, label: s.label }));
    const owned = v.queue.filter((e) => e.owner === m.idx);
    const hasQueue = (personal(mode) || mode === "queue") && owned.length > 0;
    const entries = [...sources.map((s) => ({ ...s, queue: false })), ...(hasQueue ? [{ id: QUEUE_SOURCE, label: "", queue: true }] : [])];
    for (const s of entries) {
      const queue = s.queue;
      const onStage = same(v.stage, m.idx, s.id);
      // Nobody can start a queue whose owner is away, so the host refuses it (`queue_ready`).
      const away = queue && m.away;
      const what = !queue ? s.label : mine ? "your queue" : `${m.name}'s queue`;
      let play: Play = null;
      if (mode === "open") {
        // `Intent::TakeStage` in Open mode.
        const name = !queue ? `Put ${what} on stage` : mine ? "Put your queue on stage" : `Put ${what} on stage`;
        play = { kind: "take", disabled: onStage || away, name, title: away ? `${m.name} is away` : "Put on stage" };
      } else if (mode === "elected") {
        // `Intent::Vote`: a share, or a queue that can win.
        const voted = same(v.members.find((x) => x.idx === v.me)?.vote, m.idx, s.id);
        play = {
          kind: "vote",
          pressed: voted,
          disabled: away && !voted,
          name: `Vote for ${what}`,
          title: away ? `${m.name} is away` : voted ? "Remove vote" : "Vote",
        };
      }
      let mark: Mark = null;
      if (mode === "elected") mark = { kind: "votes", n: v.members.filter((x) => same(x.vote, m.idx, s.id)).length };
      else if (mode === "roundRobin") {
        const turn = turns.findIndex((k) => same(k, m.idx, s.id));
        if (turn >= 0) mark = { kind: "turn", n: turn + 1 };
      } else if (mode === "queue" && queue) {
        mark = { kind: "place", n: v.queue.findIndex((e) => e.owner === m.idx) + 1 };
      }
      const state: State = onStage ? "stage" : same(next, m.idx, s.id) ? "next" : queue ? null : "live";
      const tracks = queue
        ? owned.map((e, i) => ({ id: e.id, place: mode === "queue" ? v.queue.indexOf(e) + 1 : i + 1 }))
        : [];
      rows.push({ member: m.idx, source: s.id, queue, mark, state, play, solo: !mine && published(s.id), tracks });
    }
  }
  return rows;
}
