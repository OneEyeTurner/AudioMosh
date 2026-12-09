// The "Ready to play" rows as pure rules over the room view: which sources get a row, the mode's
// mark on each, its state and its play button. The only import is a type, so `node --test` runs it
// as is. The rules mirror `crates/mosh-core/src/room.rs`; round robin's come from the turns the host
// sends. `ReadyList.svelte` only draws what this returns.
import type { Rule, TurnsView } from "./api";

/** The reserved source a member's queue plays on. */
const QUEUE_SOURCE = 255;

export interface Key { member: number; source: number }
export interface ReadyView {
  me: number;
  mode: { kind: string; turnMs?: number };
  stage: Key | null;
  members: { idx: number; name: string; away: boolean; vote: Key | null; sources: { id: number; label: string }[] }[];
  queue: { id: number; owner: number }[];
  /** Round robin's turns. Absent when the host sent none (a 0.4.0 host): the old display. */
  turns?: TurnsView | null;
}

/** What the mode adds to a row: Elected's votes, Round robin's turn, Queue mode's place. `n` is the
 * first turn. `turns` is every turn the member plays this round ("Turns 2, 5"), with a 0.4.0 host's
 * one turn alone. */
export type Mark = { kind: "votes"; n: number } | { kind: "turn"; n: number; turns: number[] } | { kind: "place"; n: number } | null;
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
  /** Round robin's words under the state's chip, from the turns: "song 2 of 3" on stage, "after this
   * song" or "in 2 songs" on the next row. Null when the chip says it all. */
  note: string | null;
  /** The member has no block in the sequence: the row says "Not in the sequence". */
  out: boolean;
}

const same = (a: Key | null | undefined, m: number, s: number) => !!a && a.member === m && a.source === s;

/** Whether a member's queue is their own and plays when it holds the stage. Mirrors
 * `RoomState::current_track`, where Round robin plays no queue. */
const personal = (mode: string) => mode === "open" || mode === "elected";

/** Each member with a live share, in member order (a 0.4.0 host's round robin, which sends no turns), with the source that takes their turn: the lowest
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

/** The row that takes the stage next, if any. Round robin without turns: the turn after the stage's
 * member, wrapping, as `rr_next` picks it. Round robin with turns: `turnsNext`. Queue mode: the owner of the second entry, whose queue plays
 * once the head ends, as `queue_stage` follows the queue's head. Nothing when that is the row
 * already on stage. */
function nextKey(v: ReadyView): Key | null {
  let next: Key | null = null;
  if (v.mode.kind === "roundRobin" && v.turns) {
    next = turnsNext(v, v.turns);
  } else if (v.mode.kind === "roundRobin" && v.stage) {
    const turns = rotation(v);
    const after = v.stage.member;
    next = turns.find((k) => k.member > after) ?? turns[0] ?? null;
  } else if (v.mode.kind === "queue") {
    const e = v.queue[1];
    next = e ? { member: e.owner, source: QUEUE_SOURCE } : null;
  }
  return next && !same(v.stage, next.member, next.source) ? next : null;
}

/** What `member` plays on their turn, as `turn_share` does: their queue while it has songs, else
 * their lowest live share. */
function turnSource(v: ReadyView, member: number): Key | null {
  if (v.queue.some((e) => e.owner === member)) return { member, source: QUEUE_SOURCE };
  const ids = (v.members.find((m) => m.idx === member)?.sources ?? []).map((s) => s.id).filter((id) => id !== QUEUE_SOURCE);
  return ids.length ? { member, source: Math.min(...ids) } : null;
}

/** The row of the member who plays next. */
function turnsNext(v: ReadyView, t: TurnsView): Key | null {
  return t.nextUp === null ? null : turnSource(v, t.nextUp);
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

const songs = (n: number) => (n === 1 ? "1 song" : `${n} songs`);

/** The words under the state column's chip for one row of a round robin with turns. */
function turnNote(t: TurnsView, onStage: boolean, isNext: boolean): string | null {
  const timed = t.rule.slot.kind === "time";
  if (onStage) {
    const slots = t.now[t.at]?.slots ?? 1;
    if (timed) return slots > 1 ? `slot ${Math.min(t.songsDone + 1, slots)} of ${slots}` : null;
    return `song ${Math.min(t.songsDone + 1, slots)} of ${slots}`;
  }
  if (isNext) {
    if (t.onStage === null) return null;
    if (timed) return t.finishing ? "after this song" : "after this turn";
    return t.slotsLeft <= 1 ? "after this song" : `in ${songs(t.slotsLeft)}`;
  }
  return null;
}

export function readyRows(v: ReadyView): Row[] {
  const mode = v.mode.kind;
  const turns = mode === "roundRobin" ? v.turns ?? null : null;
  // A 0.4.0 host sends no turns: its rotation is the old display.
  const legacy = mode === "roundRobin" && !turns ? rotation(v) : [];
  const next = nextKey(v);
  const rows: Row[] = [];
  for (const m of v.members) {
    const mine = m.idx === v.me;
    const published = (id: number) => m.sources.some((s) => s.id === id);
    const sources = m.sources.filter((s) => s.id !== QUEUE_SOURCE).map((s) => ({ id: s.id, label: s.label }));
    const owned = v.queue.filter((e) => e.owner === m.idx);
    const hasQueue = (personal(mode) || mode === "queue" || !!turns) && owned.length > 0;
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
        if (turns) {
          const ns = turnNumbers(turns, m.idx);
          if (ns.length) mark = { kind: "turn", n: ns[0], turns: ns };
        } else {
          const turn = legacy.findIndex((k) => same(k, m.idx, s.id));
          if (turn >= 0) mark = { kind: "turn", n: turn + 1, turns: [turn + 1] };
        }
      } else if (mode === "queue" && queue) {
        mark = { kind: "place", n: v.queue.findIndex((e) => e.owner === m.idx) + 1 };
      }
      const state: State = onStage ? "stage" : same(next, m.idx, s.id) ? "next" : queue ? null : "live";
      const note = turns ? turnNote(turns, onStage, state === "next") : null;
      const out = turns !== null && !inSequence(turns, m.idx);
      const tracks = queue
        ? owned.map((e, i) => ({ id: e.id, place: mode === "queue" ? v.queue.indexOf(e) + 1 : i + 1 }))
        : [];
      rows.push({ member: m.idx, source: s.id, queue, mark, state, play, solo: !mine && published(s.id), tracks, note, out });
    }
  }
  return rows;
}

/** The most slots whose letters are spelled out one by one. */
const SPELLED_SLOTS = 16;
/** The most characters of letters the mode chip shows before it says "Custom". */
export const CHIP_LETTERS = 14;

/** `member`'s letter: A joined first, then B. A member outside `order` has none: "?". */
function letterOf(member: number, order: number[]): string {
  const i = order.indexOf(member);
  return i < 0 ? "?" : String.fromCharCode(65 + i);
}

/** The sequence as letters, one group per block: "AAA B CC A D". Past 16 slots each block is its
 * letter and count, "A×9 B×9 C×9", and a block of one slot is its letter alone. */
export function letters(rule: Pick<Rule, "blocks">, order: number[]): string {
  const total = rule.blocks.reduce((n, b) => n + b.slots, 0);
  return rule.blocks
    .map((b) => {
      const l = letterOf(b.member, order);
      return total <= SPELLED_SLOTS ? l.repeat(b.slots) : b.slots === 1 ? l : `${l}×${b.slots}`;
    })
    .join(" ");
}

/** The scheme the mode chip shows beside "Round robin": "ABAB", "ABBA", "Shuffle", or a Custom
 * sequence's letters while they fit [`CHIP_LETTERS`] characters, else "Custom". Shuffle each round
 * wins over the rest, since it decides the order the room plays. */
export function scheme(rule: Pick<Rule, "blocks" | "follows" | "shuffle">, order: number[]): string {
  if (rule.shuffle) return "Shuffle";
  if (rule.follows === "inTurn") return "ABAB";
  if (rule.follows === "snake") return "ABBA";
  const spelled = letters(rule, order);
  return spelled.length <= CHIP_LETTERS ? spelled : "Custom";
}
