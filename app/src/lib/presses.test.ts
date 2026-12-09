// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { DONE_MS, NO_ANSWER, PRESS_WAIT_MS, answered, hostLeft, pressStatus, refocusAt, settled, started } from "./presses.ts";

const SHARE = { member: 2, source: 0 };
const OTHER = { member: 3, source: 0 };

test("a press that went through shows its tick, then clears", () => {
  const p = started(SHARE, "next", 1000);
  assert.equal(pressStatus(p, SHARE), "Next: waiting for the player.");
  const a = answered(p, { key: SHARE, action: "next", message: null }, 1015);
  assert.equal(a.message, null);
  assert.equal(a.press?.state, "done");
  assert.equal(pressStatus(a.press, SHARE), "Next: done.");
  assert.equal(settled(a.press, 1015 + DONE_MS - 1).press?.state, "done");
  assert.deepEqual(settled(a.press, 1015 + DONE_MS), { press: null, message: null });
});

test("the combined key goes by the name the design gives it", () => {
  assert.equal(pressStatus(started(SHARE, "playPause", 0), SHARE), "Play or pause: waiting for the player.");
});

test("a refused press ends with the room's reason", () => {
  const p = started(SHARE, "playPause", 0);
  const why = "Only the host and the sharer can control this player.";
  assert.deepEqual(answered(p, { key: SHARE, action: "playPause", message: why }, 40), { press: null, message: why });
});

test("an answer nothing waits for changes nothing and says nothing", () => {
  const p = started(SHARE, "next", 0);
  for (const e of [
    { key: OTHER, action: "next", message: "Too fast. Try again in a moment." },
    { key: SHARE, action: "previous", message: null },
  ]) {
    assert.deepEqual(answered(p, e, 10), { press: p, message: null });
  }
  assert.deepEqual(answered(null, { key: SHARE, action: "next", message: "No player to control." }, 10), { press: null, message: null });
  const done = answered(p, { key: SHARE, action: "next", message: null }, 10).press;
  assert.deepEqual(answered(done, { key: SHARE, action: "next", message: null }, 20), { press: done, message: null });
});

test("a press the room never answers gives up on its own", () => {
  const p = started(SHARE, "previous", 500);
  assert.deepEqual(settled(p, 500 + PRESS_WAIT_MS - 1), { press: p, message: null });
  assert.deepEqual(settled(p, 500 + PRESS_WAIT_MS), { press: null, message: NO_ANSWER });
});

test("the bar speaks only of its own share's press", () => {
  assert.equal(pressStatus(started(SHARE, "next", 0), OTHER), "");
  assert.equal(pressStatus(null, SHARE), "");
});

test("a host change ends a press still waiting, and leaves a tick alone", () => {
  const p = started(SHARE, "next", 0);
  assert.deepEqual(hostLeft(p), { press: null, message: NO_ANSWER });
  const done = answered(p, { key: SHARE, action: "next", message: null }, 50).press;
  assert.deepEqual(hostLeft(done), { press: done, message: null });
  assert.deepEqual(hostLeft(null), { press: null, message: null });
});

test("a key that goes hands the focus to the key at its place, else the last, else none", () => {
  // Previous goes from Previous, Play/Pause and Next: Play/Pause is at its place now.
  assert.equal(refocusAt(0, 2), 0);
  // Next goes from the end of the row: the last key left.
  assert.equal(refocusAt(2, 2), 1);
  assert.equal(refocusAt(1, 0), null);
});
