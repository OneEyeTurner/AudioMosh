// The pure rules of the sequencer: how a preset fills the row, how a block moves, grows or goes,
// what a screen reader hears, and whether Save is on. `mosh-core`'s `turns.rs` has the last word on
// every limit; this mirrors `fit_each`, `fill` and `Sequence::check`. No Svelte or Tauri imports,
// so `node --test` runs `sequencer.test.ts`.

import type { Block, Rule } from "./api";

/** `MAX_SEQUENCE_SLOTS` in `mosh-core`. */
export const MAX_SLOTS = 64;
/** `MAX_BLOCK_SLOTS` in `mosh-core`. */
export const MAX_BLOCK = 9;
/** Slots in one bar of the row. */
export const BAR_SLOTS = 16;
export const MAX_BARS = 4;

export type Preset = "inTurn" | "snake";
/** The three buttons: Shuffle is In turn with the switch on. */
export type PresetButton = "inTurn" | "snake" | "shuffle";

export const total = (blocks: Block[]): number => blocks.reduce((n, b) => n + b.slots, 0);

/** The largest count, 1 to 9, with which `preset` gives each of `n` members a block in 64 slots. */
export function fitEach(preset: Preset, n: number): number {
  const per = Math.max(1, (preset === "snake" ? 2 : 1) * n);
  return Math.min(MAX_BLOCK, Math.max(1, Math.floor(MAX_SLOTS / per)));
}

/** The count a following rule really plays: its own, cut to fit. */
export const effectiveEach = (preset: Preset, each: number, n: number): number =>
  Math.max(1, Math.min(each, MAX_BLOCK, fitEach(preset, n)));

/** The row a preset gives `members` (join order). It never leaves a member out. */
export function fill(preset: Preset, members: number[], each: number): Block[] {
  const slots = effectiveEach(preset, each, members.length);
  const row = members.map((member) => ({ member, slots }));
  return preset === "snake" ? [...row, ...[...members].reverse().map((member) => ({ member, slots }))] : row;
}

/** The rule's row as the editor shows it: a following preset is rebuilt from the room. */
export function normalize(rule: Rule, members: number[]): Rule {
  const blocks = rule.follows ? fill(rule.follows, members, rule.each) : rule.blocks.map((b) => ({ ...b }));
  return { ...rule, blocks, slot: { ...rule.slot } };
}

/** Which of the three buttons is pressed. Custom has none. */
export function pressed(rule: Pick<Rule, "follows" | "shuffle">): PresetButton | null {
  if (rule.follows === "snake") return "snake";
  if (rule.follows === "inTurn") return rule.shuffle ? "shuffle" : "inTurn";
  return null;
}

/** "Snake · follows the room", "Custom". */
export function kindOf(rule: Pick<Rule, "follows" | "shuffle">): string {
  const p = pressed(rule);
  if (!p) return "Custom";
  return `${p === "inTurn" ? "In turn" : p === "snake" ? "Snake" : "Shuffle"} · follows the room`;
}

/** A preset button: it fills the row and follows the room. */
export function applyPreset(rule: Rule, button: PresetButton, members: number[]): Rule {
  const follows: Preset = button === "snake" ? "snake" : "inTurn";
  return { ...rule, follows, shuffle: button === "shuffle", blocks: fill(follows, members, rule.each) };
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
export function unit(n: number, slot: Rule["slot"]): string {
  return slot.kind === "song" ? `${n} song${n === 1 ? "" : "s"}` : `${n} slot${n === 1 ? "" : "s"}`;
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
export function previewRounds(button: PresetButton, each: number, members = 4): Block[][] {
  const ids = Array.from({ length: members }, (_, i) => i);
  const row = fill(button === "snake" ? "snake" : "inTurn", ids, each);
  if (button !== "shuffle") return [row, row];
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
export const previewText = (round: Block[]): string => round.map((b) => String.fromCharCode(65 + b.member).repeat(b.slots)).join(" ");

/** "A turn lasts at most 20 min, 10 min a song." for Settings. */
export function atMost(slot: "song" | "time", each: number, longMin: number, timeSec: number, cut: boolean): string {
  const span = (sec: number) => (sec % 60 === 0 && sec >= 60 ? `${sec / 60} min` : `${sec} s`);
  if (slot === "song") return `A turn lasts at most ${Math.min(each * longMin, 60)} min, ${longMin} min a song.`;
  return cut
    ? `A turn lasts ${span(each * timeSec)}.`
    : `A turn lasts ${span(each * timeSec)}, plus the rest of the song that plays, ${longMin} min at most.`;
}
