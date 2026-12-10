import type { KeyView, TurnsView } from "./api";
import { countdown, savedRule, slotOf, songs } from "./turns.ts";
import { MAX_STAGE } from "./seats.ts";
import { QUEUE_SOURCE, sameKey } from "./util.ts";

export interface ReadyView {
  me: number;
  mode: { kind: string; turnMs?: number };
  stage: KeyView | null;
  /** Every seat, in Multi. */
  seats: { key: KeyView }[];
  members: { idx: number; name: string; away: boolean; vote: KeyView | null; sources: { id: number; label: string }[] }[];
  queue: { id: number; owner: number }[];
  /** Round robin's turns. Null in any other mode, and when a 0.4.0 host sends none: the old display. */
  turns: TurnsView | null;
  /** In Queue mode, what takes the stage when the stream on it ends. */
  queueNext: KeyView | null;
}

export interface Votes { kind: "votes"; n: number; voters: number[]; share: number; tiesStage: boolean }
export type RowMark = Votes | { kind: "turn"; turns: number[] } | { kind: "place"; n: number } | { kind: "seat"; n: number } | null;
export type State = "stage" | "next" | "live" | null;
/** Why a row off stage and not Next waits: its member is away; in round robin, plays only from the
 * next round, is out of the sequence, or is a share that plays after the member's queue. */
export type Tag = "away" | "nextRound" | "out" | "afterQueue" | null;
export const TAG_WORD: Record<NonNullable<Tag>, string> = {
  away: "Away",
  nextRound: "From the next round",
  out: "Not in the sequence",
  afterQueue: "After their queue",
};
export type Play =
  | { kind: "take"; disabled: boolean; name: string; title: string }
  | { kind: "vote"; pressed: boolean; disabled: boolean; name: string; title: string }
  /** Join, Swap in or Leave on my own source in Multi. `JoinButton` reads which from the seats. */
  | { kind: "seat"; name: string }
  | null;
export interface Track { id: number; place: number }
export interface Row {
  member: number;
  source: number;
  queue: boolean;
  mark: RowMark;
  state: State;
  play: Play;
  tracks: Track[];
  note: string | null;
  tag: Tag;
  /** On stage, and its owner's app has not started it yet. */
  starting: boolean;
}

/** The member whose queue holds the stage while their app has not published it: the queue is picked, and its owner's
 * app starts it as it follows the stage. The host gives it `START_WAIT_MS` and else gives the stage back, so the
 * row and the stage card say "Starting…" until the source shows. Multi seats start on their owners' own Join. */
export function startingOwner(v: Pick<ReadyView, "mode" | "stage" | "members">): number | null {
  const at = v.stage;
  if (v.mode.kind === "multi" || !at || at.source !== QUEUE_SOURCE) return null;
  const owner = v.members.find((m) => m.idx === at.member);
  return owner && !owner.away && !owner.sources.some((s) => s.id === QUEUE_SOURCE) ? owner.idx : null;
}

/** The Multi row's mark: "Seat 2 of 4". */
export const seatWords = (n: number) => `Seat ${n} of ${MAX_STAGE}`;

/** What a share's row says when its player shows no song: the title and the line under it. A share of everything
 * has no app name to show, so the title says whose computer it is. */
export function noSong(kind: string, label: string, mine: boolean): { title: string; sub: string } {
  return { title: kind === "system" ? `Everything on ${mine ? "your" : "their"} computer` : label, sub: "No song shown" };
}

/** The stream that took the one stage since the last view, or null. `before` is that view's first seat, undefined
 * before the first view. A Multi seat takes nothing, and Multi's first seat is the one that stays when the room
 * leaves Multi, so it takes nothing then either. */
export function tookStage(before: KeyView | null | undefined, v: Pick<ReadyView, "mode" | "stage">): KeyView | null {
  const at = v.stage;
  if (before === undefined || !at || v.mode.kind === "multi" || sameKey(before, at.member, at.source)) return null;
  return at;
}

/** What a screen reader hears when the votes put `k` on the Elected stage. Empty when no vote that counts names it:
 * a stage the host gave back after a queue did not start has taken it with none. */
export function wonWords(v: ReadyView, k: KeyView): string {
  const m = v.members.find((x) => x.idx === k.member);
  if (!m || v.mode.kind !== "elected" || !tally(v).has(`${k.member}:${k.source}`)) return "";
  const mine = m.idx === v.me;
  const label = m.sources.find((s) => s.id === k.source)?.label;
  const what = k.source === QUEUE_SOURCE || !label ? (mine ? "Your queue" : `${m.name}'s queue`) : mine ? `Your ${label}` : `${m.name}'s ${label}`;
  return `${what} has the most votes and is on stage.`;
}

function rotation(v: ReadyView): KeyView[] {
  const out: KeyView[] = [];
  for (const m of [...v.members].sort((a, b) => a.idx - b.idx)) {
    if (m.away) continue;
    const ids = m.sources.map((s) => s.id).filter((id) => id !== QUEUE_SOURCE);
    if (ids.length) out.push({ member: m.idx, source: Math.min(...ids) });
  }
  return out;
}

function canWin(v: ReadyView, k: KeyView): boolean {
  const m = v.members.find((x) => x.idx === k.member);
  if (!m) return false;
  const published = m.sources.some((s) => s.id === k.source);
  if (k.source !== QUEUE_SOURCE) return published;
  return v.queue.some((e) => e.owner === k.member) && (!m.away || published);
}

function tally(v: ReadyView): Map<string, { key: KeyView; n: number }> {
  const out = new Map<string, { key: KeyView; n: number }>();
  for (const m of v.members) {
    if (!m.vote || !canWin(v, m.vote)) continue;
    const id = `${m.vote.member}:${m.vote.source}`;
    out.set(id, { key: m.vote, n: (out.get(id)?.n ?? 0) + 1 });
  }
  return out;
}

function runnerUp(v: ReadyView, counted: Map<string, { key: KeyView; n: number }>): KeyView | null {
  let best: { key: KeyView; n: number } | null = null;
  for (const c of counted.values()) {
    if (sameKey(v.stage, c.key.member, c.key.source)) continue;
    const ahead = !best || c.n > best.n || (c.n === best.n && (c.key.member - best.key.member || c.key.source - best.key.source) < 0);
    if (ahead) best = c;
  }
  return v.stage && best ? best.key : null;
}

function nextKey(v: ReadyView, counted: Map<string, { key: KeyView; n: number }>): KeyView | null {
  let next: KeyView | null = null;
  if (v.mode.kind === "elected") {
    next = runnerUp(v, counted);
  } else if (v.turns) {
    next = v.turns.nextKey;
  } else if (v.mode.kind === "roundRobin" && v.stage) {
    const turns = rotation(v);
    const after = v.stage.member;
    next = turns.find((k) => k.member > after) ?? turns[0] ?? null;
  } else if (v.mode.kind === "queue") {
    next = v.queueNext;
  }
  return next && !sameKey(v.stage, next.member, next.source) ? next : null;
}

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

/** Whether `member` plays from the next round: a preset follows the room, so it has every member. */
function inSavedRule(t: TurnsView, member: number): boolean {
  const rule = savedRule(t);
  return rule.follows !== null || rule.blocks.some((b) => b.member === member);
}

function turnNote(t: TurnsView, onStage: boolean, isNext: boolean, left: number): string | null {
  const timed = t.rule.slot.kind === "time";
  if (onStage) {
    const { n, of } = slotOf(t);
    if (timed) return of > 1 ? `slot ${n} of ${of}` : null;
    return `song ${n} of ${of}`;
  }
  if (isNext) {
    if (t.onStage === null) return null;
    if (timed) return t.phase === "finishing" ? "after this song" : `in ${countdown(left)}`;
    return t.slotsLeft <= 1 ? "after this song" : `in ${songs(t.slotsLeft)}`;
  }
  return null;
}

/** `left` is the time left in a timed turn, for Next's countdown. */
export function readyRows(v: ReadyView, left = 0): Row[] {
  const mode = v.mode.kind;
  const turns = v.turns;
  // A 0.4.0 host sends no turns: its rotation is the old display, and its round robin plays no queue.
  const oldRoundRobin = mode === "roundRobin" && !turns;
  const legacy = oldRoundRobin ? rotation(v) : [];
  const counted = mode === "elected" ? tally(v) : new Map<string, { key: KeyView; n: number }>();
  const next = nextKey(v, counted);
  const starting = startingOwner(v);
  const cast = v.members.filter((x) => x.vote).length;
  const stageVotes = v.stage ? (counted.get(`${v.stage.member}:${v.stage.source}`)?.n ?? 0) : 0;
  const rows: Row[] = [];
  for (const m of v.members) {
    const mine = m.idx === v.me;
    const sources = m.sources.filter((s) => s.id !== QUEUE_SOURCE).map((s) => ({ id: s.id, label: s.label }));
    const owned = v.queue.filter((e) => e.owner === m.idx);
    const firstShare = sources.length ? Math.min(...sources.map((s) => s.id)) : null;
    const inRound = !!turns && turns.now.some((p) => p.member === m.idx);
    const entries = [...sources.map((s) => ({ ...s, queue: false })), ...(owned.length > 0 && !oldRoundRobin ? [{ id: QUEUE_SOURCE, label: "", queue: true }] : [])];
    for (const s of entries) {
      const queue = s.queue;
      const seat = mode === "multi" ? v.seats.findIndex((x) => sameKey(x.key, m.idx, s.id)) + 1 : 0;
      const onStage = mode === "multi" ? seat > 0 : sameKey(v.stage, m.idx, s.id);
      const away = queue && m.away;
      const what = !queue ? s.label : mine ? "your queue" : `${m.name}'s queue`;
      let play: Play = null;
      if (mode === "open") {
        const name = !queue ? `Put ${what} on stage` : mine ? "Put your queue on stage" : `Put ${what} on stage`;
        play = { kind: "take", disabled: onStage || away, name, title: away ? `${m.name} is away` : "Put on stage" };
      } else if (mode === "elected") {
        const voted = sameKey(v.members.find((x) => x.idx === v.me)?.vote, m.idx, s.id);
        play = {
          kind: "vote",
          pressed: voted,
          disabled: away && !voted,
          name: `Vote for ${what}`,
          title: away ? `${m.name} is away` : voted ? "Remove vote" : "Vote",
        };
      } else if (mode === "multi" && mine) {
        play = { kind: "seat", name: what };
      }
      let mark: RowMark = null;
      if (mode === "elected") {
        const voters = v.members.filter((x) => sameKey(x.vote, m.idx, s.id)).map((x) => x.idx);
        const n = counted.get(`${m.idx}:${s.id}`)?.n ?? 0;
        const tiesStage = !!v.stage && !onStage && n > 0 && n === stageVotes;
        mark = { kind: "votes", n: voters.length, voters, share: cast ? voters.length / cast : 0, tiesStage };
      }
      else if (mode === "roundRobin") {
        if (turns) {
          const ns = turnNumbers(turns, m.idx);
          if (ns.length) mark = { kind: "turn", turns: ns };
        } else {
          const turn = legacy.findIndex((k) => sameKey(k, m.idx, s.id));
          if (turn >= 0) mark = { kind: "turn", turns: [turn + 1] };
        }
      } else if (mode === "queue" && queue) {
        mark = { kind: "place", n: v.queue.findIndex((e) => e.owner === m.idx) + 1 };
      } else if (seat > 0) {
        mark = { kind: "seat", n: seat };
      }
      const state: State = onStage ? "stage" : sameKey(next, m.idx, s.id) ? "next" : queue ? null : "live";
      const note = turns ? turnNote(turns, onStage, state === "next", left) : null;
      let tag: Tag = null;
      if (state === "stage" || state === "next") tag = null;
      else if (m.away) tag = "away";
      else if (turns && !inRound) tag = inSavedRule(turns, m.idx) ? "nextRound" : "out";
      else if (turns && !queue && owned.length > 0 && s.id === firstShare) tag = "afterQueue";
      const tracks = queue
        ? owned.map((e, i) => ({ id: e.id, place: mode === "queue" ? v.queue.indexOf(e) + 1 : i + 1 }))
        : [];
      rows.push({ member: m.idx, source: s.id, queue, mark, state, play, tracks, note, tag, starting: queue && onStage && starting === m.idx });
    }
  }
  return rows;
}

/** What waits instead of playing: in Queue mode every share that neither holds the stage nor plays next, because the
 * queue plays. They leave the list for one dashed card at its end. Round robin keeps its "Not in the sequence" rows. */
export function splitWaiting(rows: Row[], mode: string, queued: number): { active: Row[]; waiting: Row[]; title: string } {
  if (mode !== "queue") return { active: rows, waiting: [], title: "" };
  const waits = (r: Row) => !r.queue && r.state !== "stage" && r.state !== "next";
  return {
    active: rows.filter((r) => !waits(r)),
    waiting: rows.filter(waits),
    title: queued > 0 ? "Shares wait while the queue plays" : "Shares wait in Queue mode",
  };
}
