// The "Ready to play" rows as pure rules over the room view: which sources get a row, the mode's
// mark on each, its state and its play button. The only imports are types, `turns.ts` and `util.ts`,
// so `node --test` runs it as is. The rules mirror `crates/mosh-core/src/room.rs`; round robin's
// come from the turns the host sends. `ReadyList.svelte` only draws what this returns.
import type { KeyView, TurnsView } from "./api";
import { slotOf, songs } from "./turns.ts";
import { QUEUE_SOURCE, sameKey } from "./util.ts";

export interface ReadyView {
  me: number;
  mode: { kind: string; turnMs?: number };
  stage: KeyView | null;
  members: { idx: number; name: string; away: boolean; vote: KeyView | null; sources: { id: number; label: string }[] }[];
  queue: { id: number; owner: number }[];
  /** Round robin's turns. Null in any other mode, and when a 0.4.0 host sends none: the old display. */
  turns: TurnsView | null;
}

/** What the mode adds to a row: Elected's votes, Round robin's turn, Queue mode's place. `n` is the
 * first turn. `turns` is every turn the member plays this round ("Turns 2, 5"), with a 0.4.0 host's
 * one turn alone. */
export type RowMark = { kind: "votes"; n: number } | { kind: "turn"; n: number; turns: number[] } | { kind: "place"; n: number } | null;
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
  mark: RowMark;
  state: State;
  play: Play;
  /** Solo is offered: a source of someone else's that is published, so there is a stream to hear. */
  solo: boolean;
  /** A queue row's songs in order. Empty for a share. */
  tracks: Track[];
  /** Round robin's words under the state's chip, from the turns: "song 2 of 3" on stage, "after this
   * song" or "in 2 songs" on the next row. Null when the chip says it all. */
  note: string | null;
  /** The member has no block in the sequence: the row says "Not in the sequence". */
  out: boolean;
}

/** Each member with a live share, in member order, with the source that takes their turn: the
 * lowest share that is not the queue. A member who is away is left out. A 0.4.0 host's round
 * robin sends no turns, so this stands in for them. */
function rotation(v: ReadyView): KeyView[] {
  const out: KeyView[] = [];
  for (const m of [...v.members].sort((a, b) => a.idx - b.idx)) {
    if (m.away) continue;
    const ids = m.sources.map((s) => s.id).filter((id) => id !== QUEUE_SOURCE);
    if (ids.length) out.push({ member: m.idx, source: Math.min(...ids) });
  }
  return out;
}

/** The row that takes the stage next, if any. Round robin with turns: the stream the host says is
 * next. Without turns (a 0.4.0 host): the turn after the stage's member, wrapping. Queue mode: the
 * owner of the second entry, whose queue plays once the head ends, as `queue_stage` follows the
 * queue's head. Nothing when that is the row already on stage. */
function nextKey(v: ReadyView): KeyView | null {
  let next: KeyView | null = null;
  if (v.turns) {
    next = v.turns.nextKey;
  } else if (v.mode.kind === "roundRobin" && v.stage) {
    const turns = rotation(v);
    const after = v.stage.member;
    next = turns.find((k) => k.member > after) ?? turns[0] ?? null;
  } else if (v.mode.kind === "queue") {
    const e = v.queue[1];
    next = e ? { member: e.owner, source: QUEUE_SOURCE } : null;
  }
  return next && !sameKey(v.stage, next.member, next.source) ? next : null;
}

/** The turns `member` plays this round, counted over the blocks of members still in the room: a
 * block whose member left (`member: null`) takes no number. */
function turnNumbers(t: TurnsView, member: number): number[] {
  const out: number[] = [];
  let n = 0;
  for (const p of t.now) {
    if (p.member === null) continue;
    n++;
    if (p.member === member) out.push(n);
  }
  return out;
}

/** Whether the host's sequence, as saved, holds a block of `member`. A saved change counts at once. */
function inSequence(t: TurnsView, member: number): boolean {
  return t.now.some((p) => p.member === member) || (t.next ?? t.rule).blocks.some((b) => b.member === member);
}

/** The words under the state column's chip for one row of a round robin with turns. */
function turnNote(t: TurnsView, onStage: boolean, isNext: boolean): string | null {
  const timed = t.rule.slot.kind === "time";
  if (onStage) {
    const { n, of } = slotOf(t);
    if (timed) return of > 1 ? `slot ${n} of ${of}` : null;
    return `song ${n} of ${of}`;
  }
  if (isNext) {
    if (t.onStage === null) return null;
    if (timed) return t.phase === "finishing" ? "after this song" : "after this turn";
    return t.slotsLeft <= 1 ? "after this song" : `in ${songs(t.slotsLeft)}`;
  }
  return null;
}

export function readyRows(v: ReadyView): Row[] {
  const mode = v.mode.kind;
  const turns = v.turns;
  // A 0.4.0 host sends no turns: its rotation is the old display, and its round robin plays no queue.
  const oldRoundRobin = mode === "roundRobin" && !turns;
  const legacy = oldRoundRobin ? rotation(v) : [];
  const next = nextKey(v);
  const rows: Row[] = [];
  for (const m of v.members) {
    const mine = m.idx === v.me;
    const published = (id: number) => m.sources.some((s) => s.id === id);
    const sources = m.sources.filter((s) => s.id !== QUEUE_SOURCE).map((s) => ({ id: s.id, label: s.label }));
    const owned = v.queue.filter((e) => e.owner === m.idx);
    const entries = [...sources.map((s) => ({ ...s, queue: false })), ...(owned.length > 0 && !oldRoundRobin ? [{ id: QUEUE_SOURCE, label: "", queue: true }] : [])];
    for (const s of entries) {
      const queue = s.queue;
      const onStage = sameKey(v.stage, m.idx, s.id);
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
        const voted = sameKey(v.members.find((x) => x.idx === v.me)?.vote, m.idx, s.id);
        play = {
          kind: "vote",
          pressed: voted,
          disabled: away && !voted,
          name: `Vote for ${what}`,
          title: away ? `${m.name} is away` : voted ? "Remove vote" : "Vote",
        };
      }
      let mark: RowMark = null;
      if (mode === "elected") mark = { kind: "votes", n: v.members.filter((x) => sameKey(x.vote, m.idx, s.id)).length };
      else if (mode === "roundRobin") {
        if (turns) {
          const ns = turnNumbers(turns, m.idx);
          if (ns.length) mark = { kind: "turn", n: ns[0], turns: ns };
        } else {
          const turn = legacy.findIndex((k) => sameKey(k, m.idx, s.id));
          if (turn >= 0) mark = { kind: "turn", n: turn + 1, turns: [turn + 1] };
        }
      } else if (mode === "queue" && queue) {
        mark = { kind: "place", n: v.queue.findIndex((e) => e.owner === m.idx) + 1 };
      }
      const state: State = onStage ? "stage" : sameKey(next, m.idx, s.id) ? "next" : queue ? null : "live";
      const note = turns ? turnNote(turns, onStage, state === "next") : null;
      const out = !!turns && !inSequence(turns, m.idx);
      const tracks = queue
        ? owned.map((e, i) => ({ id: e.id, place: mode === "queue" ? v.queue.indexOf(e) + 1 : i + 1 }))
        : [];
      rows.push({ member: m.idx, source: s.id, queue, mark, state, play, solo: !mine && published(s.id), tracks, note, out });
    }
  }
  return rows;
}
