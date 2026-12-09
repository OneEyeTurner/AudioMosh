// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  addBlock, applyPreset, bars, bumpBlock, capped, fill, fitEach, kindOf, moveBlock, normalize, previewRounds, previewText,
  removeBlock, sameRule, saveState, say, stepEach, total, unit,
} from "./sequencer.ts";

const song = { kind: "song" };
const rule = (blocks, extra = {}) => ({ blocks, follows: null, each: 1, shuffle: false, slot: song, longSongMs: 600_000, ...extra });
const b = (member, slots = 1) => ({ member, slots });
const text = (blocks) => blocks.map((x) => `${x.member}x${x.slots}`).join(" ");

test("In turn gives each member one block, Snake the same then reversed", () => {
  assert.equal(text(fill("inTurn", [0, 1, 2], 1)), "0x1 1x1 2x1");
  assert.equal(text(fill("snake", [0, 1, 2], 2)), "0x2 1x2 2x2 2x2 1x2 0x2");
});

test("a preset lowers its count to fit 64 slots and never leaves a member out", () => {
  assert.equal(fitEach("snake", 6), 5);
  assert.equal(total(fill("snake", [0, 1, 2, 3, 4, 5], 9)), 60);
  assert.equal(fitEach("inTurn", 2), 9);
  assert.equal(fitEach("inTurn", 16), 4);
  assert.equal(fitEach("snake", 16), 2);
  assert.equal(fitEach("snake", 40), 1);
  assert.equal(fill("inTurn", [0, 1], 20)[0].slots, 9);
});

test("a preset button sets what follows and the shuffle switch", () => {
  const r = applyPreset(rule([b(0)]), "shuffle", [0, 1]);
  assert.deepEqual([r.follows, r.shuffle, text(r.blocks)], ["inTurn", true, "0x1 1x1"]);
  assert.equal(kindOf(r), "Shuffle · follows the room");
  assert.equal(kindOf(applyPreset(r, "snake", [0, 1])), "Snake · follows the room");
  assert.equal(kindOf(applyPreset(r, "inTurn", [0, 1])), "In turn · follows the room");
  assert.equal(kindOf(rule([b(0)])), "Custom");
});

test("the count stepper stops at 1 and at the fit", () => {
  const snake = applyPreset(rule([]), "snake", [0, 1, 2, 3, 4, 5]);
  assert.equal(stepEach(snake, [0, 1, 2, 3, 4, 5], -1), null);
  let r = snake;
  for (let i = 0; i < 4; i++) r = stepEach(r, [0, 1, 2, 3, 4, 5], 1);
  assert.equal(r.each, 5);
  assert.equal(stepEach(r, [0, 1, 2, 3, 4, 5], 1), null);
  assert.ok(capped(r, 6));
  assert.ok(!capped(snake, 6));
  assert.equal(stepEach(rule([b(0)]), [0], 1), null);
});

test("a kept count above the fit shows the fit and steps down from it", () => {
  const r = { ...applyPreset(rule([]), "snake", [0, 1, 2, 3, 4, 5]), each: 9 };
  assert.equal(stepEach(r, [0, 1, 2, 3, 4, 5], -1).each, 4);
  assert.equal(normalize(r, [0, 1, 2, 3, 4, 5]).blocks[0].slots, 5);
});

test("any edit makes the sequence Custom", () => {
  const r = applyPreset(rule([]), "snake", [0, 1]);
  assert.equal(addBlock(r, 0, "Ada").rule.follows, null);
  assert.equal(bumpBlock(r, 0, 1, "Ada").rule.follows, null);
  assert.equal(removeBlock(r, 0, "Ada").rule.follows, null);
  assert.equal(moveBlock(r, 0, 1).follows, null);
});

test("add puts a block x1 at the end or at a place, and refuses at 64 slots", () => {
  const r = rule([b(0, 2), b(1)]);
  assert.equal(text(addBlock(r, 2, "Cy").rule.blocks), "0x2 1x1 2x1");
  const e = addBlock(r, 2, "Cy", 1);
  assert.equal(text(e.rule.blocks), "0x2 2x1 1x1");
  assert.equal(e.say, "Added Cy, 1 song, place 2 of 3.");
  const full = rule(Array.from({ length: 8 }, () => b(0, 8)));
  const refused = addBlock(full, 1, "Bo");
  assert.equal(refused.rule, null);
  assert.equal(refused.say, "The sequence is full: 64 of 64 slots.");
});

test("a block grows to 9 and shrinks to 1, and says why it stops", () => {
  const r = rule([b(0, 9), b(1, 1)]);
  assert.match(bumpBlock(r, 0, 1, "Ada").say, /most a block holds/);
  assert.equal(bumpBlock(r, 0, 1, "Ada").rule, null);
  assert.match(bumpBlock(r, 1, -1, "Bo").say, /Delete removes it/);
  assert.equal(bumpBlock(r, 1, 1, "Bo").rule.blocks[1].slots, 2);
  const full = rule([...Array.from({ length: 7 }, () => b(0, 9)), b(1, 1)]);
  assert.equal(total(full.blocks), 64);
  assert.equal(bumpBlock(full, 7, 1, "Bo").say, "No room: 64 of 64 slots.");
});

test("remove names the block that takes focus", () => {
  const r = rule([b(0), b(1), b(2)]);
  assert.equal(removeBlock(r, 1, "Bo").at, 1);
  assert.equal(removeBlock(r, 2, "Cy").at, 1);
  const last = removeBlock(rule([b(0)]), 0, "Ada");
  assert.equal(last.at, -1);
  assert.equal(last.say, "Removed Ada. 0 blocks left.");
});

test("moving keeps every block and clamps at the ends", () => {
  const r = rule([b(0), b(1), b(2)]);
  assert.equal(text(moveBlock(r, 0, 1).blocks), "1x1 0x1 2x1");
  assert.equal(text(moveBlock(r, 0, 9).blocks), "1x1 2x1 0x1");
  assert.equal(moveBlock(r, 0, -1), null);
  assert.equal(moveBlock(r, 2, 2), null);
  assert.equal(text(r.blocks), "0x1 1x1 2x1");
});

test("the announcements read as the design words them", () => {
  const r = rule([b(0), b(1), b(2, 2), b(3), b(4)]);
  assert.equal(say.pickedUp("Cy", r, 2), "Picked up Cy, 2 songs, place 3 of 5.");
  assert.equal(say.moved("Cy", 3, 5), "Cy, place 4 of 5.");
  assert.equal(say.dropped("Cy", 3, 5), "Dropped Cy at place 4 of 5.");
  assert.equal(say.putBack("Cy", 2, 5), "Put Cy back at place 3 of 5.");
  assert.equal(unit(3, { kind: "time", ms: 30_000, cut: false }), "3 slots");
});

test("the row cuts into bars of 16 and a block crossing a bar continues", () => {
  assert.equal(bars([]).length, 1);
  const two = bars([b(0, 9), b(1, 9)]);
  assert.equal(two.length, 2);
  assert.deepEqual(two[0].map((s) => [s.block, s.col, s.span, s.cont]), [[0, 1, 9, false], [1, 10, 7, false]]);
  assert.deepEqual(two[1].map((s) => [s.block, s.col, s.span, s.cont]), [[1, 1, 2, true]]);
  assert.equal(bars([b(0, 9), b(1, 7)]).length, 2, "a full bar leaves a bar to grow into");
  assert.equal(bars(Array.from({ length: 8 }, () => b(0, 8))).length, 4);
  assert.equal(bars(Array.from({ length: 16 }, () => b(0, 1))).length, 2);
});

test("Save is off for an empty row and for what already plays", () => {
  const playing = rule([b(0), b(1)]);
  assert.deepEqual(saveState(rule([]), playing), { on: false, why: "Add at least one member." });
  assert.deepEqual(saveState(playing, playing), { on: false, why: "Changes play from the next round." });
  assert.equal(saveState(rule([b(1), b(0)]), playing).on, true);
  assert.equal(saveState({ ...playing, longSongMs: 300_000 }, playing).on, true);
  assert.equal(saveState({ ...playing, slot: { kind: "time", ms: 30_000, cut: false } }, playing).on, true);
  assert.equal(saveState(rule([b(1), b(0)]), playing, "Turn length is 10 to 3600 seconds.").on, false);
});

test("a following preset compares by its count, not its rebuilt blocks", () => {
  const a = applyPreset(rule([]), "snake", [0, 1]);
  const old = { ...a, blocks: [] };
  assert.ok(sameRule(a, old));
  assert.ok(!sameRule(a, { ...a, each: 2 }));
  assert.ok(!sameRule(a, { ...a, shuffle: true }));
});

test("the Settings preview gives 4 made-up members, two rounds", () => {
  assert.equal(previewRounds("snake", 2).map(previewText).join(" · "), "AA BB CC DD DD CC BB AA · AA BB CC DD DD CC BB AA");
  assert.equal(previewRounds("inTurn", 1).map(previewText)[0], "A B C D");
  const [r1, r2] = previewRounds("shuffle", 2);
  assert.deepEqual([...r1].map((x) => x.member).sort(), [0, 1, 2, 3]);
  assert.notEqual(r2[0].member, r1[3].member);
  assert.deepEqual(previewRounds("shuffle", 2), previewRounds("shuffle", 2));
});
