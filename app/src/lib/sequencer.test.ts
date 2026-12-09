import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  addBlock, addStep, applyPreset, atMost, blockKey, bars, bumpBlock, capped, chooseSlot, choosePreset, dropStep, fill, fitEach, kindOf, moveBlock, rowFor,
  previewRounds, previewText, putBackStep, removeBlock, removeStep, sameRule, saveState, say, setCut, setLongSong, setSlotSeconds, stepCount, stepEach,
  toggleShuffle, total, dropLeavers, unit, MAX_BLOCK, MAX_SLOTS,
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
  assert.equal(rowFor(r, [0, 1, 2, 3, 4, 5]).blocks[0].slots, 5);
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

const names = { 0: "Ada", 1: "Bo", 2: "Cy" };
const name = (m) => names[m] ?? "Someone";
const editor = (blocks, over = {}) => ({ rule: rule(blocks), cur: 0, pick: null, ...over });
const order = (ed) => ed.rule.blocks.map((x) => x.member).join("");

test("Space picks a block up and drops it where it is", () => {
  const picked = blockKey(editor([b(0), b(1, 2)]), " ", 1, name);
  assert.equal(picked.say, "Picked up Bo, 2 songs, place 2 of 2.");
  assert.equal(picked.editor.pick.from, 1);
  assert.equal(picked.editor.cur, 1);
  const dropped = blockKey(picked.editor, " ", 1, name);
  assert.equal(dropped.say, "Dropped Bo at place 2 of 2.");
  assert.equal(dropped.editor.pick, null);
});

test("with a block picked up the arrows move it, and stop at the ends", () => {
  let step = blockKey(editor([b(0), b(1), b(2)], { pick: { orig: rule([b(0), b(1), b(2)]), from: 0 } }), "ArrowRight", 0, name);
  assert.equal(order(step.editor), "102");
  assert.equal(step.editor.cur, 1);
  assert.equal(step.say, "Ada, place 2 of 3.");
  assert.deepEqual(step.focus, { block: 1 });
  step = blockKey(step.editor, "ArrowLeft", 1, name);
  assert.equal(order(step.editor), "012");
  step = blockKey(step.editor, "ArrowLeft", 0, name);
  assert.equal(order(step.editor), "012", "no further left");
  assert.equal(step.say, null, "and nothing new to announce");
  assert.equal(step.focus, null);
});

test("without a pick the arrows only move the focus, and Home and End jump", () => {
  const ed = editor([b(0), b(1), b(2)]);
  const right = blockKey(ed, "ArrowDown", 0, name);
  assert.deepEqual([right.editor.cur, right.focus, order(right.editor)], [1, { block: 1 }, "012"]);
  assert.equal(blockKey(ed, "ArrowLeft", 0, name).focus, null, "the first block has nothing before it");
  assert.deepEqual(blockKey(ed, "End", 0, name).focus, { block: 2 });
  assert.deepEqual(blockKey(ed, "Home", 2, name).focus, { block: 0 });
});

test("+ and - change a block's count and say why when they cannot", () => {
  const more = blockKey(editor([b(0, 2)]), "+", 0, name);
  assert.equal(more.editor.rule.blocks[0].slots, 3);
  assert.equal(more.say, "Ada, 3 songs.");
  assert.equal(blockKey(editor([b(0, 3)]), "_", 0, name).editor.rule.blocks[0].slots, 2);
  const least = blockKey(editor([b(0)]), "-", 0, name);
  assert.equal(least.editor.rule.blocks[0].slots, 1);
  assert.match(least.say, /the least a block holds/);
  const most = blockKey(editor([b(0, 9)]), "=", 0, name);
  assert.match(most.say, /the most a block holds/);
});

test("Delete removes the block, drops any pick and sends focus on", () => {
  const ed = editor([b(0), b(1), b(2)], { pick: { orig: rule([b(0), b(1), b(2)]), from: 1 } });
  const step = blockKey(ed, "Delete", 1, name);
  assert.equal(order(step.editor), "02");
  assert.equal(step.editor.pick, null);
  assert.deepEqual(step.focus, { block: 1 }, "the next block");
  assert.equal(step.say, "Removed Bo. 2 blocks left.");
  assert.deepEqual(blockKey(editor([b(0), b(1)]), "Backspace", 1, name).focus, { block: 0 }, "the last block when the end goes");
  assert.deepEqual(blockKey(editor([b(1)]), "Delete", 0, name).focus, { trayMember: 1 }, "the member's tile when the row empties");
});

test("a key the sequencer does not own is left to the browser", () => {
  assert.equal(blockKey(editor([b(0)]), "Tab", 0, name), null);
  assert.equal(blockKey(editor([b(0)]), "a", 0, name), null);
  assert.equal(blockKey(editor([b(0)]), " ", 5, name), null, "no such block");
});

test("Escape puts a picked-up block back, and does nothing without one", () => {
  const orig = rule([b(0), b(1), b(2)]);
  const moved = { rule: rule([b(1), b(2), b(0)]), cur: 2, pick: { orig, from: 0 } };
  const step = putBackStep(moved, name);
  assert.equal(order(step.editor), "012");
  assert.deepEqual([step.editor.cur, step.editor.pick, step.focus], [0, null, { block: 0 }]);
  assert.equal(step.say, "Put Ada back at place 1 of 3.");
  assert.equal(putBackStep(editor([b(0)]), name), null);
});

test("a tile dropped on the row, and a block dragged along it", () => {
  const added = addStep(editor([b(0)]), 1, "Bo", 0);
  assert.equal(order(added.editor), "10");
  assert.equal(added.editor.cur, 0);
  assert.equal(added.say, "Added Bo, 1 song, place 1 of 2.");
  const full = addStep(editor(Array.from({ length: 64 }, () => b(0))), 1, "Bo");
  assert.equal(full.editor.rule.blocks.length, 64, "a full row refuses");
  assert.equal(full.say, "The sequence is full: 64 of 64 slots.");
  const dragged = dropStep(editor([b(0), b(1)]), 0, 1, "Ada");
  assert.equal(order(dragged.editor), "10");
  assert.equal(dragged.say, "Ada, place 2 of 2.");
  assert.equal(dropStep(editor([b(0), b(1)]), 0, 0, "Ada"), null, "dropped where it was");
  assert.equal(removeStep(editor([b(0)]), 4, "x").editor.rule.blocks.length, 1, "no such block");
});

test("what a screen reader hears when a preset, the count, shuffle or a slot setting changes", () => {
  const room = [0, 1];
  const snake = choosePreset(rule([]), "snake", room);
  assert.equal(snake.say, "Snake: A B B A. It follows the room.");
  assert.equal(snake.rule.follows, "snake");
  assert.equal(choosePreset(rule([]), "shuffle", room).rule.shuffle, true);
  const more = stepCount(applyPreset(rule([]), "inTurn", room), room, 1);
  assert.equal(more.say, "Each member plays 2 songs. AA BB.");
  assert.equal(stepCount(rule([b(0)]), room, 1), null, "a Custom row has no count");
  assert.match(toggleShuffle(rule([])).say, /^Shuffle each round is on\./);
  assert.equal(toggleShuffle(rule([], { shuffle: true })).say, "Shuffle each round is off.");
  const time = chooseSlot(rule([]), "time", { ms: 45_000, cut: true });
  assert.deepEqual(time.rule.slot, { kind: "time", ms: 45_000, cut: true });
  assert.equal(time.say, "A slot is a stretch of time, 45 seconds.");
  assert.equal(chooseSlot(time.rule, "time", { ms: 1, cut: false }), null, "already time");
  assert.equal(chooseSlot(time.rule, "song", { ms: 1, cut: false }).say, "A slot is one song.");
  assert.equal(setSlotSeconds(time.rule, 20).rule.slot.ms, 20_000);
  assert.equal(setSlotSeconds(rule([]), 20), null, "song slots have no length");
  assert.equal(setCut(time.rule, false).say, "The song finishes after time is up.");
  assert.equal(setCut(rule([]), true), null);
  assert.deepEqual([setLongSong(rule([]), 15).rule.longSongMs, setLongSong(rule([]), 15).say], [900_000, "A long song ends after 15 min."]);
});

test("Save sends only members still in the room", () => {
  const draft = rule([b(0), b(5, 2), b(1)]);
  assert.equal(text(dropLeavers(draft, [0, 1]).blocks), "0x1 1x1");
  assert.equal(dropLeavers(draft, [0, 1, 5]), draft, "nobody left: the same rule");
  assert.deepEqual(dropLeavers(rule([b(5)]), [0]).blocks, [], "an empty row cannot be saved");
  assert.equal(saveState(dropLeavers(rule([b(5)]), [0]), rule([b(0)])).on, false);
});

test("a count reads as the song or slot it counts", () => {
  assert.equal(unit(1, { kind: "time", ms: 1000, cut: false }), "1 slot");
  assert.equal(unit(2, { kind: "song" }), "2 songs");
});

test("atMost words the longest turn", () => {
  assert.equal(atMost("song", 2, 10, 60, false), "A turn lasts at most 20 min, 10 min a song.");
  assert.equal(atMost("song", 9, 30, 60, false), "A turn lasts at most 60 min, 30 min a song.", "capped at the longest turn");
  assert.equal(atMost("time", 2, 10, 60, true), "A turn lasts 2 min.");
  assert.equal(atMost("time", 1, 10, 45, false), "A turn lasts 45 s, plus the rest of the song that plays, 10 min at most.");
});

test("the preview spells its rounds from the preset table", () => {
  assert.equal(previewText(previewRounds("snake", 1, 3)[0]), "A B C C B A");
  assert.equal(previewText(previewRounds("inTurn", 2, 2)[1]), "AA BB");
  const [r1, r2] = previewRounds("shuffle", 1, 4);
  assert.deepEqual(r1.map((x) => x.member).sort(), [0, 1, 2, 3]);
  assert.notEqual(r1[r1.length - 1].member, r2[0].member, "a new round does not start with the member who ended the last");
});

test("the limits copy mosh-core's, which the host enforces", () => {
  const rust = readFileSync(new URL("../../../crates/mosh-core/src/turns.rs", import.meta.url), "utf8");
  const limit = (name) => Number(new RegExp(`pub const ${name}: \\w+ = (\\d+);`).exec(rust)?.[1]);
  assert.equal(MAX_SLOTS, limit("MAX_SEQUENCE_SLOTS"));
  assert.equal(MAX_BLOCK, limit("MAX_BLOCK_SLOTS"));
});
