// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { LOOP, MAX_MORE, OFF, PRESS_WAIT_MS, canAddPlay, canDropPlay, oneFewer, oneMore, pressBase, repeatLabel, repeatWords, toggleLoop } from "./repeat.ts";

test("Play again adds one play at a time, up to 10 in all", () => {
  let r = OFF;
  for (let i = 1; i <= MAX_MORE; i++) {
    r = oneMore(r);
    assert.deepEqual(r, { kind: "times", more: i });
  }
  assert.equal(canAddPlay(r), false);
  assert.deepEqual(oneMore(r), r, "never past the room's limit");
  assert.equal(repeatLabel(r), "×10");
});

test("one play fewer counts down to playing once", () => {
  assert.deepEqual(oneFewer({ kind: "times", more: 2 }), { kind: "times", more: 1 });
  assert.deepEqual(oneFewer({ kind: "times", more: 1 }), OFF);
  assert.deepEqual(oneFewer(OFF), OFF);
});

test("a loop is not a count", () => {
  assert.deepEqual(oneMore(LOOP), LOOP);
  assert.deepEqual(oneFewer(LOOP), LOOP);
  assert.equal(canAddPlay(LOOP), false);
  assert.deepEqual(toggleLoop({ kind: "times", more: 3 }), LOOP);
  assert.deepEqual(toggleLoop(LOOP), OFF);
});

test("the chip and the words name the plays from now", () => {
  assert.equal(repeatLabel(OFF), "");
  assert.equal(repeatLabel({ kind: "times", more: 2 }), "×3");
  assert.equal(repeatLabel(LOOP), "Loop");
  assert.equal(repeatWords({ kind: "times", more: 1 }), "plays 2 times");
  assert.equal(repeatWords(LOOP), "loops until turned off");
  assert.equal(repeatWords(OFF), "");
});

test("a quick second press builds on the first until the room shows it", () => {
  const room = OFF;
  const first = { repeat: oneMore(room), at: 1000 };
  assert.deepEqual(oneMore(pressBase(room, first, 1200)), { kind: "times", more: 2 }, "double press adds two plays");
  assert.deepEqual(pressBase({ kind: "times", more: 1 }, first, 1200), first.repeat, "the room caught up: the same value");
  assert.deepEqual(pressBase(room, first, 1000 + PRESS_WAIT_MS), room, "a press the room never showed is forgotten");
  assert.deepEqual(pressBase(room, undefined, 1200), room);
});

test("only a count can lose a play", () => {
  assert.equal(canDropPlay({ kind: "times", more: 1 }), true);
  assert.equal(canDropPlay(OFF), false);
  assert.equal(canDropPlay(LOOP), false);
});
