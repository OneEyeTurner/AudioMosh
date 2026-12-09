// The pure rules of the sequencer: how a preset fills the row, how a block moves, grows or goes,
// the keyboard's pick, move and drop, what a screen reader hears for each, and whether Save is on.
// `mosh-core`'s `turns.rs` has the last word on every limit; this mirrors `fit_each`, `fill` and
// `Sequence::check`. No Svelte or Tauri imports, so `node --test` runs `sequencer.test.ts`.

import type { Block, Rule, SlotView } from "./api";
import { MAX_TURN_SEC } from "./settings.ts";
import { PRESETS, letterAt, letters, preset, presetOf, unitNoun, type Follows, type PresetId } from "./turns.ts";
import { fmtTurn } from "./util.ts";

/** `MAX_SEQUENCE_SLOTS` in `mosh-core`. */
export const MAX_SLOTS = 64;
/** `MAX_BLOCK_SLOTS` in `mosh-core`. */
export const MAX_BLOCK = 9;
/** Slots in one bar of the row. */
export const BAR_SLOTS = 16;
export const MAX_BARS = 4;

export const total = (blocks: Block[]): number => blocks.reduce((n, b) => n + b.slots, 0);

/** The largest count, 1 to 9, with which `preset` gives each of `n` members a block in 64 slots. */
export function fitEach(follows: Follows, n: number): number {
  const per = Math.max(1, (follows === "snake" ? 2 : 1) * n);
  return Math.min(MAX_BLOCK, Math.max(1, Math.floor(MAX_SLOTS / per)));
}

/** The count a following rule really plays: its own, cut to fit. */
export const effectiveEach = (follows: Follows, each: number, n: number): number =>
  Math.max(1, Math.min(each, MAX_BLOCK, fitEach(follows, n)));

/** The row a preset gives `members` (join order). It never leaves a member out. */
export function fill(follows: Follows, members: number[], each: number): Block[] {
  const slots = effectiveEach(follows, each, members.length);
  const row = members.map((member) => ({ member, slots }));
  return follows === "snake" ? [...row, ...[...members].reverse().map((member) => ({ member, slots }))] : row;
}

/** The rule's row as the editor shows it: a following preset is rebuilt from the room. */
export function normalize(rule: Rule, members: number[]): Rule {
  const blocks = rule.follows ? fill(rule.follows, members, rule.each) : rule.blocks.map((b) => ({ ...b }));
  return { ...rule, blocks, slot: { ...rule.slot } };
}

/** Which of the three buttons is pressed. Custom has none. */
export function pressed(rule: Pick<Rule, "follows" | "shuffle">): PresetId | null {
  return presetOf(rule)?.id ?? null;
}

/** "Snake · follows the room", "Custom". */
export function kindOf(rule: Pick<Rule, "follows" | "shuffle">): string {
  const p = presetOf(rule);
  return p ? `${p.name} · follows the room` : "Custom";
}

/** A preset button: it fills the row and follows the room. */
export function applyPreset(rule: Rule, id: PresetId, members: number[]): Rule {
  const { follows, shuffle } = preset(id);
  return { ...rule, follows, shuffle, blocks: fill(follows, members, rule.each) };
}

/** The count stepper while a preset follows the room. Null when it cannot move that way. */
export function stepEach(rule: Rule, members: number[], by: 1 | -1): Rule | null {
  if (!rule.follows) return null;
  const now = effectiveEach(rule.follows, rule.each, members.length);
  const each = now + by;
  if (each < 1 || each > fitEach(rule.follows, members.length)) return null;
  return { ...rule, each, blocks: fill(rule.follows, members, each) };
}

/** Whether the count shows its "most that fits" note. */
export function capped(rule: Rule, n: number): boolean {
  if (!rule.follows) return false;
  const fit = fitEach(rule.follows, n);
  return fit < MAX_BLOCK && rule.each >= fit;
}

const custom = (rule: Rule, blocks: Block[]): Rule => ({ ...rule, follows: null, blocks });

export type Edit = { rule: Rule; at: number; say: string } | { rule: null; at: number; say: string };

/** `n` slots in the rule's unit. */
export function unit(n: number, slot: SlotView): string {
  return `${n} ${unitNoun(slot.kind, n)}`;
}

const placeOf = (i: number, n: number) => `place ${i + 1} of ${n}`;

/** Adds a block ×1 at `at` (default the end). Refused at 64 slots. */
export function addBlock(rule: Rule, member: number, name: string, at?: number): Edit {
  if (total(rule.blocks) >= MAX_SLOTS) return { rule: null, at: -1, say: `The sequence is full: ${MAX_SLOTS} of ${MAX_SLOTS} slots.` };
  const i = Math.max(0, Math.min(rule.blocks.length, at ?? rule.blocks.length));
  const blocks = [...rule.blocks];
  blocks.splice(i, 0, { member, slots: 1 });
  return { rule: custom(rule, blocks), at: i, say: `Added ${name}, ${unit(1, rule.slot)}, ${placeOf(i, blocks.length)}.` };
}

/** Grows or shrinks a block by one slot. Refused at 9, at 1 and at 64 slots, with the reason. */
export function bumpBlock(rule: Rule, i: number, by: 1 | -1, name: string): Edit {
  const b = rule.blocks[i];
  if (!b) return { rule: null, at: i, say: "" };
  if (by > 0 && b.slots >= MAX_BLOCK) return { rule: null, at: i, say: `${name} is at ${unit(MAX_BLOCK, rule.slot)}, the most a block holds.` };
  if (by > 0 && total(rule.blocks) >= MAX_SLOTS) return { rule: null, at: i, say: `No room: ${MAX_SLOTS} of ${MAX_SLOTS} slots.` };
  if (by < 0 && b.slots <= 1) return { rule: null, at: i, say: `${name} is at 1, the least a block holds. Delete removes it.` };
  const blocks = rule.blocks.map((x, k) => (k === i ? { ...x, slots: x.slots + by } : x));
  return { rule: custom(rule, blocks), at: i, say: `${name}, ${unit(b.slots + by, rule.slot)}.` };
}

/** Removes a block. `at` is the block that should take focus: the next, else the last, else -1. */
export function removeBlock(rule: Rule, i: number, name: string): Edit {
  if (!rule.blocks[i]) return { rule: null, at: i, say: "" };
  const blocks = rule.blocks.filter((_, k) => k !== i);
  const left = `${blocks.length} block${blocks.length === 1 ? "" : "s"} left`;
  return { rule: custom(rule, blocks), at: Math.min(i, blocks.length - 1), say: `Removed ${name}. ${left}.` };
}

/** Moves the block at `from` so it sits at index `to` (clamped). Null when it would not move. */
export function moveBlock(rule: Rule, from: number, to: number): Rule | null {
  const t = Math.max(0, Math.min(rule.blocks.length - 1, to));
  if (!rule.blocks[from] || t === from) return null;
  const blocks = [...rule.blocks];
  const [b] = blocks.splice(from, 1);
  blocks.splice(t, 0, b);
  return custom(rule, blocks);
}

export const say = {
  pickedUp: (name: string, rule: Rule, i: number) => `Picked up ${name}, ${unit(rule.blocks[i].slots, rule.slot)}, ${placeOf(i, rule.blocks.length)}.`,
  moved: (name: string, i: number, n: number) => `${name}, ${placeOf(i, n)}.`,
  dropped: (name: string, i: number, n: number) => `Dropped ${name} at ${placeOf(i, n)}.`,
  putBack: (name: string, i: number, n: number) => `Put ${name} back at ${placeOf(i, n)}.`,
  dragging: (name: string) => `Dragging ${name}.`,
  /** A block's name for assistive tech: who, how many slots, and where in the row. */
  block: (name: string, rule: Rule, i: number) => `${name}, ${unit(rule.blocks[i].slots, rule.slot)}, ${placeOf(i, rule.blocks.length)}`,
};

/** The blocks cut into bars of 16 slots: a block that crosses a bar continues in the next. */
export interface Seg { block: number; col: number; span: number; cont: boolean }
export function bars(blocks: Block[]): Seg[][] {
  const tot = total(blocks);
  const n = Math.min(MAX_BARS, Math.max(1, Math.ceil(tot / BAR_SLOTS) + (tot > 0 && tot < MAX_SLOTS && tot % BAR_SLOTS === 0 ? 1 : 0)));
  const out: Seg[][] = Array.from({ length: n }, () => []);
  let c = 0;
  blocks.forEach((b, block) => {
    const s0 = c;
    c += b.slots;
    for (let k = Math.floor(s0 / BAR_SLOTS); k <= Math.floor((c - 1) / BAR_SLOTS); k++) {
      const a = Math.max(s0, k * BAR_SLOTS);
      const z = Math.min(c, k * BAR_SLOTS + BAR_SLOTS);
      out[k].push({ block, col: a - k * BAR_SLOTS + 1, span: z - a, cont: a > s0 });
    }
  });
  return out;
}

export const sameBlocks = (a: Block[], b: Block[]): boolean =>
  a.length === b.length && a.every((x, i) => x.member === b[i].member && x.slots === b[i].slots);

const sameSlot = (a: Rule["slot"], b: Rule["slot"]): boolean =>
  a.kind === "song" ? b.kind === "song" : b.kind === "time" && a.ms === b.ms && a.cut === b.cut;

/** Whether two rules play the same. A following preset's blocks are the room's to rebuild, so only
 * a Custom row compares them. */
export function sameRule(a: Rule, b: Rule): boolean {
  return (
    a.follows === b.follows &&
    a.shuffle === b.shuffle &&
    (a.follows ? a.each === b.each : sameBlocks(a.blocks, b.blocks)) &&
    sameSlot(a.slot, b.slot) &&
    a.longSongMs === b.longSongMs
  );
}

/** Save is on for a non-empty row that differs from what plays. `why` is the words under it. */
export function saveState(draft: Rule, playing: Rule, extraError = ""): { on: boolean; why: string } {
  if (draft.blocks.length === 0) return { on: false, why: "Add at least one member." };
  if (extraError) return { on: false, why: extraError };
  return { on: !sameRule(draft, playing), why: "Changes play from the next round." };
}

/** The made-up rounds Settings draws: the row a preset gives 4 members, twice. Shuffle draws a
 * new order each round from a fixed seed, so the example does not move; it never starts round 2
 * with the member who ended round 1 when another could. */
export function previewRounds(id: PresetId, each: number, members = 4): Block[][] {
  const ids = Array.from({ length: members }, (_, i) => i);
  const { follows, shuffle } = preset(id);
  const row = fill(follows, ids, each);
  if (!shuffle) return [row, row];
  let s = 0x2545f491;
  const rnd = () => {
    s = (Math.imul(s ^ (s >>> 15), 0x2c1b3c6d) + 0x9e3779b9) >>> 0;
    return s / 0x1_0000_0000;
  };
  const shuffled = (): Block[] => {
    const a = [...row];
    for (let i = a.length - 1; i > 0; i--) {
      const j = Math.floor(rnd() * (i + 1));
      [a[i], a[j]] = [a[j], a[i]];
    }
    return a;
  };
  const r1 = shuffled();
  let r2 = shuffled();
  if (r2.length > 1 && r2[0].member === r1[r1.length - 1].member) r2 = [...r2.slice(1), r2[0]];
  return [r1, r2];
}

/** Letters for the preview, A for the first member: "AA BB CC DD". */
export const previewText = (round: Block[]): string => round.map((b) => letterAt(b.member).repeat(b.slots)).join(" ");

/** The longest a turn of song slots may last, in minutes. */
const MAX_TURN_MIN = MAX_TURN_SEC / 60;

/** "A turn lasts at most 20 min, 10 min a song." for Settings. */
export function atMost(slot: SlotView["kind"], each: number, longMin: number, timeSec: number, cut: boolean): string {
  if (slot === "song") return `A turn lasts at most ${Math.min(each * longMin, MAX_TURN_MIN)} min, ${longMin} min a song.`;
  const lasts = fmtTurn(each * timeSec * 1000);
  return cut ? `A turn lasts ${lasts}.` : `A turn lasts ${lasts}, plus the rest of the song that plays, ${longMin} min at most.`;
}

/** The blocks of members still in the room, which is all the host accepts. A member who left while
 * the editor was open leaves their blocks behind in the draft. */
export function trimLeft(rule: Rule, members: number[]): Rule {
  const blocks = rule.blocks.filter((b) => members.includes(b.member));
  return blocks.length === rule.blocks.length ? rule : { ...rule, blocks };
}

/** What a change to the rule does and what a screen reader hears for it. */
export interface Change { rule: Rule; say: string }

/** A preset button: the row it gives, spelled out. */
export function choosePreset(rule: Rule, id: PresetId, order: number[]): Change {
  const next = applyPreset(rule, id, order);
  return { rule: next, say: `${preset(id).name}: ${letters(next, order)}. It follows the room.` };
}

/** The count stepper, or null when it cannot move that way. */
export function stepCount(rule: Rule, order: number[], by: 1 | -1): Change | null {
  const next = stepEach(rule, order, by);
  if (!next) return null;
  const each = effectiveEach(next.follows!, next.each, order.length);
  return { rule: next, say: `Each member plays ${unit(each, next.slot)}. ${letters(next, order)}.` };
}

export function toggleShuffle(rule: Rule): Change {
  const shuffle = !rule.shuffle;
  return { rule: { ...rule, shuffle }, say: shuffle ? "Shuffle each round is on. The blocks play in a new order each round." : "Shuffle each round is off." };
}

/** What a time slot was last set to, so flipping to Songs and back keeps it. */
export interface LastTime { ms: number; cut: boolean }

/** The Songs and Time buttons. Null when `kind` is already the slot. */
export function chooseSlot(rule: Rule, kind: SlotView["kind"], last: LastTime): Change | null {
  if (kind === rule.slot.kind) return null;
  if (kind === "song") return { rule: { ...rule, slot: { kind: "song" } }, say: "A slot is one song." };
  return { rule: { ...rule, slot: { kind: "time", ms: last.ms, cut: last.cut } }, say: `A slot is a stretch of time, ${last.ms / 1000} seconds.` };
}

/** The slot length in seconds, already checked. Null for song slots. */
export function setSlotSeconds(rule: Rule, sec: number): Change | null {
  if (rule.slot.kind !== "time") return null;
  return { rule: { ...rule, slot: { ...rule.slot, ms: sec * 1000 } }, say: `A slot is ${sec} seconds.` };
}

export function setCut(rule: Rule, cut: boolean): Change | null {
  if (rule.slot.kind !== "time") return null;
  return { rule: { ...rule, slot: { ...rule.slot, cut } }, say: cut ? "The song is cut when time is up." : "The song finishes after time is up." };
}

export function setLongSong(rule: Rule, min: number): Change {
  return { rule: { ...rule, longSongMs: min * 60_000 }, say: `A long song ends after ${min} min.` };
}

/** Where focus goes after a keyboard edit: a block of the row, or a member's tile in the tray. */
export type Focus = { block: number } | { tray: number };
/** A block the keyboard has picked up, and the rule to put back on Escape. */
export interface PickedUp { orig: Rule; from: number }
/** What the keyboard works on: the rule, the block it is on, and the block picked up. */
export interface Editor { rule: Rule; cur: number; pick: PickedUp | null }
/** One edit: the editor after it, what a screen reader hears (null keeps what it heard), and where
 * focus goes (null leaves it). */
export interface Step { editor: Editor; say: string | null; focus: Focus | null }

const stay = (editor: Editor): Step => ({ editor, say: null, focus: null });

/** A tile added to the row: at `at`, or the end. */
export function addStep(ed: Editor, member: number, name: string, at?: number): Step {
  const e = addBlock(ed.rule, member, name, at);
  return { editor: e.rule ? { ...ed, rule: e.rule, cur: e.at } : ed, say: e.say, focus: null };
}

/** A block grown or shrunk by one slot. */
export function bumpStep(ed: Editor, i: number, by: 1 | -1, name: string): Step {
  const e = bumpBlock(ed.rule, i, by, name);
  return { editor: { ...ed, rule: e.rule ?? ed.rule, cur: i }, say: e.say, focus: null };
}

/** A block removed. Focus goes to the next block, else the last, else the member's tile. */
export function removeStep(ed: Editor, i: number, name: string): Step {
  const member = ed.rule.blocks[i]?.member;
  const e = removeBlock(ed.rule, i, name);
  if (!e.rule) return { editor: ed, say: e.say, focus: null };
  const focus: Focus = e.at >= 0 ? { block: e.at } : { tray: member! };
  return { editor: { rule: e.rule, cur: Math.max(0, e.at), pick: null }, say: e.say, focus };
}

/** A block dropped at `to` by the pointer. Null when it would not move. */
export function dropStep(ed: Editor, from: number, to: number, name: string): Step | null {
  const rule = moveBlock(ed.rule, from, to);
  if (!rule) return null;
  return { editor: { ...ed, rule, cur: to }, say: say.moved(name, to, rule.blocks.length), focus: { block: to } };
}

/** Escape while a block is picked up: the row goes back as it was. Null when nothing is picked. */
export function putBackStep(ed: Editor, name: (member: number) => string): Step | null {
  if (!ed.pick) return null;
  const { orig, from } = ed.pick;
  return {
    editor: { rule: orig, cur: from, pick: null },
    say: say.putBack(name(orig.blocks[from].member), from, orig.blocks.length),
    focus: { block: from },
  };
}

/** The keyboard on block `i`: Space picks it up and drops it, the arrows move it (or the focus,
 * while none is picked up), + and - change its count, Delete removes it, Home and End jump. Null for
 * any other key, which the browser keeps. */
export function blockKey(ed: Editor, key: string, i: number, name: (member: number) => string): Step | null {
  const b = ed.rule.blocks[i];
  if (!b) return null;
  const who = name(b.member);
  const here: Editor = { ...ed, cur: i };
  const dir = key === "ArrowRight" || key === "ArrowDown" ? 1 : key === "ArrowLeft" || key === "ArrowUp" ? -1 : 0;
  if (key === " ") {
    return ed.pick
      ? { editor: { ...here, pick: null }, say: say.dropped(who, i, ed.rule.blocks.length), focus: null }
      : { editor: { ...here, pick: { orig: ed.rule, from: i } }, say: say.pickedUp(who, ed.rule, i), focus: null };
  }
  if (dir) {
    if (ed.pick) return dropStep(here, i, i + dir, who) ?? stay(here);
    return ed.rule.blocks[i + dir] ? { editor: { ...here, cur: i + dir }, say: null, focus: { block: i + dir } } : stay(here);
  }
  if (key === "+" || key === "=") return bumpStep(here, i, 1, who);
  if (key === "-" || key === "_") return bumpStep(here, i, -1, who);
  if (key === "Delete" || key === "Backspace") return removeStep(here, i, who);
  if (key === "Home" || key === "End") {
    const cur = key === "Home" ? 0 : ed.rule.blocks.length - 1;
    return { editor: { ...here, cur }, say: null, focus: { block: cur } };
  }
  return null;
}
