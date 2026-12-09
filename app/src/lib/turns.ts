// Round robin's words and numbers for the room's screens, as pure functions over the turns view:
// the presets, the sequence's letters, the round bar's slots and their labels, the status line, the
// stage card's line, the mode chip and the toast. The host's reducer decides who plays; this only
// words what the view says. The only imports are types and `util.ts`, so `node --test` runs it as is.
import type { Mark, Played, Rule, SlotView, TurnsView } from "./api";
import { QUEUE_SOURCE, fmtTurn } from "./util.ts";

/** What follows the room: In turn forward, Snake forward then back. */
export type Follows = NonNullable<Rule["follows"]>;
/** The three presets. Shuffle is In turn with the switch on. */
export type PresetId = "inTurn" | "snake" | "shuffle";
export interface Preset {
  id: PresetId;
  name: string;
  /** The scheme the mode chip shows, or what the button says under its name. */
  sub: string;
  follows: Follows;
  shuffle: boolean;
}
/** Every preset, once. Settings, the sequencer, the chip and `hostRule` all read this table. */
export const PRESETS: readonly Preset[] = [
  { id: "inTurn", name: "In turn", sub: "ABAB", follows: "inTurn", shuffle: false },
  { id: "snake", name: "Snake", sub: "ABBA", follows: "snake", shuffle: false },
  { id: "shuffle", name: "Shuffle", sub: "new order", follows: "inTurn", shuffle: true },
];

export const preset = (id: PresetId): Preset => PRESETS.find((p) => p.id === id)!;

/** The preset a rule is: Snake whatever the switch says, In turn or Shuffle by the switch. A
 * Custom sequence follows nothing and has none. */
export function presetOf(rule: Pick<Rule, "follows" | "shuffle">): Preset | null {
  const same = PRESETS.filter((p) => p.follows === rule.follows);
  return same.find((p) => p.shuffle === rule.shuffle) ?? same[0] ?? null;
}

/** "song" or "slot", for `n` of them. */
export const unitNoun = (kind: SlotView["kind"], n: number): string => (kind === "song" ? "song" : "slot") + (n === 1 ? "" : "s");
/** "1 song", "2 songs". */
export const songs = (n: number): string => `${n} ${unitNoun("song", n)}`;

/** The letter at place `i` of the order: A for the first member to join, then B. */
export const letterAt = (i: number): string => String.fromCharCode(65 + i);

/** `member`'s letter in the room's join order. A member outside it has none: "?". */
export function letter(member: number, order: number[]): string {
  const i = order.indexOf(member);
  return i < 0 ? "?" : letterAt(i);
}

/** The most slots whose letters are spelled out one by one. */
const SPELLED_SLOTS = 16;
/** The most characters of letters the mode chip shows before it says "Custom". */
export const CHIP_LETTERS = 14;

/** The sequence as letters, one group per block: "AAA B CC A D". Past 16 slots each block is its
 * letter and count, "A×9 B×9 C×9", and a block of one slot is its letter alone. */
export function letters(rule: Pick<Rule, "blocks">, order: number[]): string {
  const total = rule.blocks.reduce((n, b) => n + b.slots, 0);
  return rule.blocks
    .map((b) => {
      const l = letter(b.member, order);
      return total <= SPELLED_SLOTS ? l.repeat(b.slots) : b.slots === 1 ? l : `${l}×${b.slots}`;
    })
    .join(" ");
}

/** The scheme the mode chip shows beside "Round robin": "ABAB", "ABBA", "Shuffle", or a Custom
 * sequence's letters while they fit [`CHIP_LETTERS`] characters, else "Custom". Shuffle each round
 * wins over the rest, since it decides the order the room plays. */
export function scheme(rule: Pick<Rule, "blocks" | "follows" | "shuffle">, order: number[]): string {
  if (rule.shuffle) return preset("shuffle").name;
  const p = presetOf(rule);
  if (p) return p.sub;
  const spelled = letters(rule, order);
  return spelled.length <= CHIP_LETTERS ? spelled : "Custom";
}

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
export interface SlotCell {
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
export function slotsOf(played: Played[], at: number | null): SlotCell[] {
  const out: SlotCell[] = [];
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
export function slotLabel(s: SlotCell, total: number, name: (member: number) => string): string {
  const who = s.member === null ? "a member who left" : name(s.member);
  const word = s.mark ? MARK_WORD[s.mark] : s.state === "now" ? "on stage now" : "still to come";
  return `Slot ${s.place} of ${total}, ${who}, ${word}.`;
}

/** "Round 4, 64 slots, slot 1 of 64, Ada now, Bo next." */
export function roundSummary(round: number, slots: SlotCell[], nowName: string | null, nextName: string | null): string {
  const at = slots.find((s) => s.state === "now");
  const n = slots.length;
  return `Round ${round}, ${n} ${n === 1 ? "slot" : "slots"}${at && nowName ? `, slot ${at.place} of ${n}, ${nowName} now` : ""}${nextName ? `, ${nextName} next` : ""}.`;
}

/** Time as m:ss, rounded up so a turn never reads 0:00 while it has time. */
export function countdown(ms: number): string {
  const s = Math.ceil(Math.max(0, ms) / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** The time left in a timed turn now: the snapshot less what passed since the view arrived. */
export function timeLeft(t: TurnsView, arrivedAt: number, now: number): number {
  if (t.phase === "finishing" || t.timeLeftMs === null) return 0;
  return Math.max(0, t.timeLeftMs - Math.max(0, now - arrivedAt));
}

/** How much of the turn's time has passed, 0 to 100. */
export function timePct(t: TurnsView, left: number): number {
  return t.turnTimeMs ? Math.min(100, Math.max(0, (1 - left / t.turnTimeMs) * 100)) : 0;
}

/** The slot on stage: the `n`th of the `of` slots in its block. */
export function slotOf(t: TurnsView): { n: number; of: number } {
  const of = t.now[t.at]?.slots ?? 1;
  return { n: Math.min(t.marked + 1, of), of };
}

/** The turn on stage in a few words: "song 2 of 3", "0:24 left", "time's up". */
export function turnWords(t: TurnsView, left: number): string {
  if (t.rule.slot.kind === "time") return t.phase === "finishing" ? "time's up" : `${countdown(left)} left`;
  const { n, of } = slotOf(t);
  return `song ${n} of ${of}`;
}

/** One pip per slot of a song turn: filled as songs end, the song on stage ringed. */
export function pips(t: TurnsView): ("on" | "cur" | "off")[] {
  const { of } = slotOf(t);
  const done = Math.min(t.marked, of);
  return Array.from({ length: of }, (_, i) => (i < done ? "on" : i === done ? "cur" : "off"));
}

export const IDLE_LINE = "The stage is empty. The first member in the sequence to share or queue starts a turn.";
export const PENDING_LINE = "The saved sequence plays from the next round.";

/** The status line as one sentence for screen readers. */
export function statusSentence(t: TurnsView, who: string | null, next: string | null, left: number): string {
  if (t.phase === "idle" || !who) return `Round ${t.round}. ${IDLE_LINE}`;
  return `Round ${t.round}. ${who}'s turn, ${turnWords(t, left)}.${next ? ` Next: ${next}.` : ""}${t.next ? ` ${PENDING_LINE}` : ""}`;
}

/** The stage card's line: "Cy's turn · song 2 of 3". While a timed turn waits for its song, what
 * comes next. */
export function stageLine(t: TurnsView, who: string, left: number): string {
  if (t.rule.slot.kind === "time" && t.phase === "finishing") return `${who}'s turn · Next · after this song`;
  return `${who}'s turn · ${turnWords(t, left)}`;
}

/** What a turn lasts, for the chip: "1 song", "2 songs", "30 s", "2 min". A preset gives each
 * member `each` slots; a Custom sequence's blocks differ, so it names one slot. */
export function slotWords(rule: Rule): string {
  const n = rule.follows ? rule.each : 1;
  return rule.slot.kind === "song" ? songs(n) : fmtTurn(rule.slot.ms * n);
}

/** The text after "Round robin" on the mode chip: "ABAB · 1 song". The saved sequence shows at once. */
export function chipSub(t: TurnsView): string {
  const rule = t.next ?? t.rule;
  return `${scheme(rule, t.order)} · ${slotWords(rule)}`;
}

/** The rule in one sentence, for a member's chip. */
export function ruleSentence(t: TurnsView, letters: string): string {
  const rule = t.next ?? t.rule;
  const unit = rule.slot.kind === "song" ? "song" : fmtTurn(rule.slot.ms);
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
  if (stage.source === QUEUE_SOURCE) return "Your turn: your queue plays now.";
  const l = label(stage.source);
  return l ? `Your turn: ${l} is on stage.` : "Your turn: your share is on stage.";
}
