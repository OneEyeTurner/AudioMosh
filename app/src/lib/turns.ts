// Round robin's words and numbers for the room's screens, as pure functions over the turns view:
// the round bar's slots and their labels, the status line, the stage card's line, the mode chip and
// the toast. The only imports are types and `ready.ts`, so `node --test` runs it as is.
import type { Mark, Played, Rule, TurnsView } from "./api";
import { scheme } from "./ready.ts";

/** What each mark is called, for screen readers and tooltips. */
export const MARK_WORD: Record<Mark, string> = {
  ended: "song ended",
  skipped: "song skipped",
  absent: "member skipped",
  paused: "paused for 30 seconds",
  cut: "cut when time was up",
  limit: "cut at the long-song limit",
  passed: "passed",
  stopped: "share stopped",
  dropped: "connection dropped",
  left: "left the room",
};

/** Each mark's symbol, as the path of a 24-px stroke icon. */
export const MARK_PATH: Record<Mark | "now", string> = {
  ended: "M5 12l5 5L20 7",
  skipped: "M5 4l10 8-10 8z M19 5v14",
  absent: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20z M5 5l14 14",
  paused: "M8 5v14 M16 5v14",
  cut: "M6 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6z M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6z M20 4L8.1 15.9 M14.5 14.5L20 20 M8.1 8.1L12 12",
  limit: "M6 2h12 M6 22h12 M8 2v4l4 4-4 4v4 M16 2v4l-4 4 4 4v4",
  passed: "M5 12h12 M12 6l6 6-6 6 M21 5v14",
  stopped: "M6 6h12v12H6z",
  dropped: "M4 4l16 16 M5 12.5a10 10 0 0 1 3-2 M10 17a3 3 0 0 1 4 0 M12 21h.01",
  left: "M9 21H5V3h4 M16 17l5-5-5-5 M21 12H9",
  now: "M6 4l14 8-14 8z",
};

export type SlotState = "done" | "now" | "plan";
export interface Slot {
  /** 1-based place in the round. */
  place: number;
  /** Null once the member left. */
  member: number | null;
  /** The block it belongs to, and whether it opens that block. */
  block: number;
  first: boolean;
  mark: Mark | null;
  state: SlotState;
}

/** Every slot of a round in play order. The slot on stage is the first unmarked one of block `at`;
 * `at` is null for a round that is over, or while nothing is on stage. */
export function slotsOf(played: Played[], at: number | null): Slot[] {
  const out: Slot[] = [];
  played.forEach((p, block) => {
    for (let j = 0; j < p.slots; j++) {
      const mark = p.marks[j] ?? null;
      const now = !mark && at === block && j === p.marks.length;
      out.push({ place: out.length + 1, member: p.member, block, first: j === 0, mark, state: mark ? "done" : now ? "now" : "plan" });
    }
  });
  return out;
}

/** "Slot 5 of 9, Cy, passed." */
export function slotLabel(s: Slot, total: number, name: (member: number) => string): string {
  const who = s.member === null ? "a member who left" : name(s.member);
  const word = s.mark ? MARK_WORD[s.mark] : s.state === "now" ? "on stage now" : "still to come";
  return `Slot ${s.place} of ${total}, ${who}, ${word}.`;
}

/** "Round 4, 64 slots, slot 1 of 64, Ada now, Bo next." */
export function roundSummary(round: number, slots: Slot[], nowName: string | null, nextName: string | null): string {
  const at = slots.find((s) => s.state === "now");
  const n = slots.length;
  return `Round ${round}, ${n} ${n === 1 ? "slot" : "slots"}${at && nowName ? `, slot ${at.place} of ${n}, ${nowName} now` : ""}${nextName ? `, ${nextName} next` : ""}.`;
}

/** Time as m:ss, rounded up so a turn never reads 0:00 while it has time. */
export function clock(ms: number): string {
  const s = Math.ceil(Math.max(0, ms) / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** The time left in a timed turn now: the snapshot less what passed since the view arrived. */
export function timeLeft(t: TurnsView, arrivedAt: number, now: number): number {
  if (t.finishing || t.timeLeftMs === null) return 0;
  return Math.max(0, t.timeLeftMs - Math.max(0, now - arrivedAt));
}

/** How much of the turn's time has passed, 0 to 100. */
export function timePct(t: TurnsView, left: number): number {
  return t.turnMs ? Math.min(100, Math.max(0, (1 - left / t.turnMs) * 100)) : 0;
}

/** The turn on stage in a few words: "song 2 of 3", "0:24 left", "time's up". */
export function turnWords(t: TurnsView, left: number): string {
  if (t.rule.slot.kind === "time") return t.finishing ? "time's up" : `${clock(left)} left`;
  const slots = t.now[t.at]?.slots ?? 1;
  return `song ${Math.min(t.songsDone + 1, slots)} of ${slots}`;
}

/** One pip per slot of a song turn: filled as songs end, the song on stage ringed. */
export function pips(t: TurnsView): ("on" | "cur" | "off")[] {
  const slots = t.now[t.at]?.slots ?? 1;
  const done = Math.min(t.songsDone, slots);
  return Array.from({ length: slots }, (_, i) => (i < done ? "on" : i === done ? "cur" : "off"));
}

export const IDLE_LINE = "The stage is empty. The first member in the sequence to share or queue starts a turn.";
export const PENDING_LINE = "The saved sequence plays from the next round.";

/** The status line as one sentence for screen readers. */
export function statusSentence(t: TurnsView, who: string | null, next: string | null, left: number): string {
  if (t.idle || t.onStage === null || !who) return `Round ${t.round}. ${IDLE_LINE}`;
  return `Round ${t.round}. ${who}'s turn, ${turnWords(t, left)}.${next ? ` Next: ${next}.` : ""}${t.next ? ` ${PENDING_LINE}` : ""}`;
}

/** The stage card's line: "Cy's turn · song 2 of 3". While a timed turn waits for its song, what
 * comes next. */
export function stageLine(t: TurnsView, who: string, left: number): string {
  if (t.rule.slot.kind === "time" && t.finishing) return `${who}'s turn · Next · after this song`;
  return `${who}'s turn · ${turnWords(t, left)}`;
}

const songs = (n: number) => (n === 1 ? "1 song" : `${n} songs`);
const span = (ms: number) => {
  const s = Math.round(ms / 1000);
  return s >= 60 && s % 60 === 0 ? `${s / 60} min` : `${s} s`;
};

/** What a turn lasts, for the chip: "1 song", "2 songs", "30 s", "2 min". A preset gives each
 * member `each` slots; a Custom sequence's blocks differ, so it names one slot. */
export function slotWords(rule: Rule): string {
  const n = rule.follows ? rule.each : 1;
  return rule.slot.kind === "song" ? songs(n) : span(rule.slot.ms * n);
}

/** The text after "Round robin" on the mode chip: "ABAB · 1 song". The saved sequence shows at once. */
export function chipSub(t: TurnsView): string {
  const rule = t.next ?? t.rule;
  return `${scheme(rule, t.order)} · ${slotWords(rule)}`;
}

/** The rule in one sentence, for a member's chip. */
export function ruleSentence(t: TurnsView, letters: string): string {
  const rule = t.next ?? t.rule;
  const unit = rule.slot.kind === "song" ? "song" : span(rule.slot.ms);
  if (!rule.follows) {
    return `The host built a sequence, ${letters || "empty"}. Each letter is one ${unit === "song" ? "song" : `${unit} slot`}.${rule.shuffle ? " The blocks play in a new order each round." : ""}`;
  }
  const order = rule.shuffle ? "in a new order each round" : rule.follows === "snake" ? "forward, then back" : "in turn";
  return `Each member plays ${slotWords(rule)} a turn, ${order}.`;
}

/** The toast to the member whose turn just started, or null. `label` names a share of mine. */
export function turnToast(prev: TurnsView | null | undefined, now: TurnsView | null | undefined, me: number, stage: { member: number; source: number } | null, label: (source: number) => string | null): string | null {
  if (!prev || !now || prev.onStage === me || now.onStage !== me) return null;
  if (!stage || stage.member !== me) return null;
  if (stage.source === 255) return "Your turn: your queue plays now.";
  const l = label(stage.source);
  return l ? `Your turn: ${l} is on stage.` : "Your turn: your share is on stage.";
}
