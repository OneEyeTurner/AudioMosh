// Speech bubbles and reactions as this screen shows them, and the limits the UI keeps so it never
// sends what the host would drop. The rules live in `mosh_core::chatter`; this module has no
// Svelte or Tauri imports, so `node --test` runs `bubbles.test.ts`.
import { feelingInfo, safeFeeling, type FeelingName } from "./feelings.ts";
import type { Look } from "./look.ts";

export type ReactionName =
  | "alien"
  | "ufo"
  | "planet"
  | "comet"
  | "galaxy"
  | "invader"
  | "telescope"
  | "potion"
  | "tractorBeam"
  | "flyby"
  | "headbang"
  | "dizzy"
  | "hype";

export interface ReactionInfo {
  name: ReactionName;
  emoji: string;
  /** What the picker's button and a screen reader say. */
  label: string;
  /** A scene the saucer plays with its own beam or trail, not a motion of the alien with its emoji as a badge. */
  scene: boolean;
  /** The protocol it came with (`mosh_core::chatter::Reaction::since`): a host that speaks an older one drops it. */
  since: number;
}

/** `mosh_core::chatter::Reaction::ALL`, in wire order: the three that came with `audiomosh/28` go
 * after the first ten, so every byte an older build knows keeps its place. The picker shows them
 * in `PICKER_ORDER`. */
export const REACTIONS: readonly ReactionInfo[] = [
  { name: "alien", emoji: "👽", label: "Alien", scene: false, since: 20 },
  { name: "ufo", emoji: "🛸", label: "UFO", scene: false, since: 20 },
  { name: "planet", emoji: "🪐", label: "Planet", scene: false, since: 20 },
  { name: "comet", emoji: "☄\uFE0F", label: "Comet", scene: false, since: 20 },
  { name: "galaxy", emoji: "🌌", label: "Galaxy", scene: false, since: 20 },
  { name: "invader", emoji: "👾", label: "Space invader", scene: false, since: 20 },
  { name: "telescope", emoji: "🔭", label: "Telescope", scene: false, since: 20 },
  { name: "potion", emoji: "🧪", label: "Potion", scene: false, since: 20 },
  { name: "tractorBeam", emoji: "🛸", label: "Tractor beam", scene: true, since: 20 },
  { name: "flyby", emoji: "🛸", label: "Saucer flyby", scene: true, since: 20 },
  { name: "headbang", emoji: "🤘", label: "Headbang", scene: false, since: 28 },
  { name: "dizzy", emoji: "😵\u200D💫", label: "Dizzy", scene: false, since: 28 },
  { name: "hype", emoji: "🙌", label: "Hype", scene: false, since: 28 },
];

export const PICKER_ORDER: readonly ReactionName[] = [
  "alien", "ufo", "planet", "comet", "galaxy", "invader", "telescope", "potion", "headbang", "dizzy", "hype", "tractorBeam", "flyby",
];

export const reactionInfo = (name: ReactionName): ReactionInfo => REACTIONS.find((r) => r.name === name) ?? REACTIONS[0];

/** Why the host cannot show `name`, when `hostSpeaks` (`RoomView.hostSpeaks`) is older than the
 * reaction; null when it can. */
export function hostCantShow(name: ReactionName, hostSpeaks: number): string | null {
  const r = reactionInfo(name);
  return r.since > hostSpeaks ? `Your host's AudioMosh is older, so it can't show ${r.label}.` : null;
}

/** As the `room://bubble` event carries it. Text is plain: show it isolated, never as markup. */
export type BubbleView = { id: number; from: number; auto: boolean; /** The feeling it shows: `plain` for a reaction and for an older peer's words. */ feeling: FeelingName } & (
  | { kind: "words"; text: string }
  | { kind: "quip"; text: string }
  | { kind: "reply"; text: string; to: number }
  | { kind: "react"; reaction: ReactionName }
);

/** `mosh_core::chatter`'s limits. `bubbles.test.ts` reads them from the Rust source. */
export const MAX_WORDS = 40;
export const BUBBLE_MS = 7_000;
export const TYPED_EVERY_MS = 5_000;
export const REACT_BURST = 3;
export const REACT_EVERY_MS = 2_000;
/** How long a reaction shows over its alien. */
export const REACTION_MS = 2_600;
/** At most this many reactions show over one alien at once; a newer one takes the oldest's place. */
export const MAX_POPS = 3;
/** A screen reader hears an automatic bubble or a reaction only this long after the last thing
 * it heard. Typed words are always read: the host already lets each member type once per 5 s. */
export const ANNOUNCE_GAP_MS = 4_000;

/** A bubble over member `from`'s alien until `until`. Each alien shows only its newest. */
export interface Shown {
  id: number;
  from: number;
  kind: "words" | "quip" | "reply";
  text: string;
  auto: boolean;
  feeling: FeelingName;
  until: number;
}

/** A reaction over member `from`'s alien until `until`. */
export interface Pop {
  id: number;
  from: number;
  reaction: ReactionName;
  until: number;
}

export interface Board {
  bubbles: Shown[];
  pops: Pop[];
}

export const EMPTY_BOARD: Board = { bubbles: [], pops: [] };

/** `board` with `v`, shown from `now`. A new bubble replaces its alien's last one, so the list
 * never grows and nothing moves. */
export function receive(board: Board, v: BubbleView, now: number): Board {
  if (v.kind === "react") {
    const mine = board.pops.filter((p) => p.from === v.from);
    const drop = mine.length >= MAX_POPS ? mine[0].id : null;
    const pop: Pop = { id: v.id, from: v.from, reaction: v.reaction, until: now + REACTION_MS };
    return { ...board, pops: [...board.pops.filter((p) => p.id !== drop), pop] };
  }
  const shown: Shown = { id: v.id, from: v.from, kind: v.kind, text: v.text, auto: v.auto, feeling: safeFeeling(v.feeling), until: now + BUBBLE_MS };
  return { ...board, bubbles: [...board.bubbles.filter((b) => b.from !== v.from), shown] };
}

/** `board` without what is gone at `now`, or `board` itself when nothing is. */
export function expire(board: Board, now: number): Board {
  const bubbles = board.bubbles.filter((b) => b.until > now);
  const pops = board.pops.filter((p) => p.until > now);
  return bubbles.length === board.bubbles.length && pops.length === board.pops.length ? board : { bubbles, pops };
}

/** When the next thing on `board` goes, or null when it is empty. */
export function nextExpiry(board: Board): number | null {
  const all = [...board.bubbles.map((b) => b.until), ...board.pops.map((p) => p.until)];
  return all.length ? Math.min(...all) : null;
}

const LINE_BREAK = /[\n\r\t\u2028\u2029]/g;
/** What `Words::new` drops: control characters and bidi embeddings, overrides and isolates. */
const DROPPED = /[\p{Cc}\u202A-\u202E\u2066-\u2069\uFFF9-\uFFFB]/gu;

/** `raw` cleaned as the host cleans typed words: one line, single spaces, trimmed. */
export function clean(raw: string): string {
  return raw.replace(LINE_BREAK, " ").replace(DROPPED, "").split(/\s+/u).filter(Boolean).join(" ");
}

const segmenter = new Intl.Segmenter(undefined, { granularity: "grapheme" });

/** Characters as a reader counts them: an emoji family or an accented letter is one. */
export function graphemes(s: string): number {
  let n = 0;
  for (const _ of segmenter.segment(s)) n++;
  return n;
}

/** `mosh_core::chatter::MAX_GRAPHEME_CHARS`: the most code points one character may hold. */
export const MAX_GRAPHEME_CHARS = 12;

/** Whether `raw` makes a bubble, as `Words::new` decides: 1 to 40 characters once cleaned, none
 * of them a pile of stacked marks, and something visible besides spaces and blanks. */
export function wordsOk(raw: string): boolean {
  const c = clean(raw);
  let n = 0;
  for (const { segment } of segmenter.segment(c)) {
    if (++n > MAX_WORDS || [...segment].length > MAX_GRAPHEME_CHARS) return false;
  }
  return n >= 1 && c.replace(/[\p{Default_Ignorable_Code_Point}\s\u2800]/gu, "").length > 0;
}

/** This member's own limits, as the host keeps them, so the UI waits instead of sending what the
 * host would drop. */
export interface Limits {
  typedAt: number | null;
  credit: number;
  since: number;
}

export const FRESH_LIMITS: Limits = { typedAt: null, credit: REACT_BURST, since: 0 };

/** How much longer than the host the UI waits to type again, so a line sent the moment the
 * wait ends still reaches the host after its own 5 s, whatever the clocks and the network do. */
export const TYPED_MARGIN_MS = 250;

/** How long until this member may type again: 0 when it may now. */
export function typedWait(l: Limits, now: number): number {
  return l.typedAt === null ? 0 : Math.max(0, l.typedAt + TYPED_EVERY_MS + TYPED_MARGIN_MS - now);
}

/** The limits after typing at `now`. */
export const typed = (l: Limits, now: number): Limits => ({ ...l, typedAt: now });

/** The reaction credit at `now`: `Lane::react` in `mosh_core::chatter`, without taking one. */
function refill(l: Limits, now: number): Limits {
  const earned = Math.floor(Math.max(0, now - l.since) / REACT_EVERY_MS);
  if (earned === 0) return l;
  const credit = Math.min(REACT_BURST, l.credit + earned);
  return { ...l, credit, since: credit === REACT_BURST ? now : l.since + earned * REACT_EVERY_MS };
}

/** The limits after a reaction at `now`, or null when the host would drop it. */
export function reacted(l: Limits, now: number): Limits | null {
  const r = refill(l, now);
  if (r.credit === 0) return null;
  return { ...r, credit: r.credit - 1, since: r.credit === REACT_BURST ? now : r.since };
}

/** How long until a reaction would go through: 0 when one would now. */
export function reactWait(l: Limits, now: number): number {
  const r = refill(l, now);
  return r.credit > 0 ? 0 : r.since + REACT_EVERY_MS - now;
}

/** What a screen reader hears of `v` from member `name`, `me` being this member. A bubble with a
 * feeling says it as a word before the text: "bo's alien says, smug: Called it." */
export function spoken(v: BubbleView, name: string, mine: boolean): string {
  const who = mine ? "You" : name;
  const how = v.feeling && v.feeling !== "plain" ? `, ${feelingInfo(v.feeling).label.toLowerCase()}` : "";
  switch (v.kind) {
    case "words":
      return mine ? `You said${how}: ${v.text}` : `${name} says${how}: ${v.text}`;
    case "quip":
    case "reply":
      return mine ? `Your alien says${how}: ${v.text}` : `${name}'s alien says${how}: ${v.text}`;
    case "react":
      return `${who} reacted: ${reactionInfo(v.reaction).label}`;
  }
}

/** What the live region shows to say `text` when it shows `shown`: a live region speaks only a
 * change, so the same line twice in a row gets a trailing no-break space. */
export function relive(shown: string, text: string): string {
  return text === shown ? `${text}\u00A0` : text;
}

/** Whether a screen reader hears `v` at `now`, having last heard something at `lastAt`. */
export function announces(v: BubbleView, lastAt: number | null, now: number): boolean {
  return v.kind === "words" || lastAt === null || now - lastAt >= ANNOUNCE_GAP_MS;
}

export const LOG_MAX = 50;

/** One line of the chat history: who said it or reacted, and what. A reaction is its emoji and name. */
export interface ChatLine {
  /** This window's count of lines, the key the history lists them by. A bubble's id is not: a new
   * host counts ids from 0 again. */
  seq: number;
  from: number;
  name: string;
  /** The speaker's alien as it was then, so a member who left keeps theirs in the history. */
  look: Look;
  text: string;
  /** Wall-clock ms, for the time beside the line. */
  at: number;
  /** An alien's own quip or answer, not typed by anyone. */
  auto: boolean;
  /** What the line was: only `words` and `react` are by hand. */
  kind: BubbleView["kind"];
}

export function lineOf(v: BubbleView, name: string, look: Look, at: number): Omit<ChatLine, "seq"> {
  const text = v.kind === "react" ? `${reactionInfo(v.reaction).emoji} ${reactionInfo(v.reaction).label}` : v.text;
  return { from: v.from, name, look, text, at, auto: v.auto, kind: v.kind };
}

/** `log` with `line` last, keeping the newest `LOG_MAX`. */
export const addLine = (log: readonly ChatLine[], line: Omit<ChatLine, "seq">): ChatLine[] =>
  [...log, { ...line, seq: (log.at(-1)?.seq ?? 0) + 1 }].slice(-LOG_MAX);

/** Whether a member did it by hand: typed words or a reaction they sent. Anything else, a quip or
 * a reply or a kind added later, is the app's own. (`auto` is the host's `is_automatic`: a quip
 * or reply only, so it is no stand-in for this rule.) */
export const byHand = (l: Pick<ChatLine, "kind">): boolean => l.kind === "words" || l.kind === "react";

/** What the chat window lists of `log`: every line, or with `handOnly` only those by hand. */
export const shownLines = (log: readonly ChatLine[], handOnly: boolean): readonly ChatLine[] =>
  handOnly ? log.filter(byHand) : log;

/** Whether a new line adds to the unread count: only a line the window would show. */
export const countsUnread = (l: Pick<ChatLine, "kind">, handOnly: boolean): boolean => !handOnly || byHand(l);

/** What the chat window says when it lists nothing. */
export function emptyText(log: readonly ChatLine[], handOnly: boolean): string {
  const hidden = log.length - shownLines(log, handOnly).length;
  if (hidden === 0) return "Nothing said yet. Words and reactions from your room show up here.";
  return `No typed words or reactions yet. ${hidden} automated ${hidden === 1 ? "line is" : "lines are"} hidden.`;
}
