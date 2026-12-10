import { test } from "node:test";
import assert from "node:assert/strict";
import { FOLD_BELOW, puckMark, puckName, startsFolded } from "./puck.ts";

const row = (over = {}) => ({ member: 1, source: 0, queue: false, mark: null, state: "live", play: null, tracks: [], note: null, tag: null, starting: false, ...over });

test("the list starts folded below 720 px and not at it", () => {
  assert.equal(FOLD_BELOW, 720);
  assert.equal(startsFolded(719), true);
  assert.equal(startsFolded(720), false);
  assert.equal(startsFolded(1280), false);
});

test("a puck is named for whose source it shows", () => {
  assert.equal(puckName("Bo", false, false, "Spotify"), "Show Bo's Spotify");
  assert.equal(puckName("Bo", false, true, ""), "Show Bo's queue");
  assert.equal(puckName("Ada", true, true, ""), "Show your queue");
  assert.equal(puckName("Ada", true, false, "mpv"), "Show your mpv");
});

test("a puck's mark is the row's state first, then the mode's mark", () => {
  assert.deepEqual(puckMark(row({ state: "stage" })), { text: "", sr: "On stage" });
  assert.deepEqual(puckMark(row({ state: "stage", starting: true, queue: true })), { text: "Starting…", sr: "Starting" });
  assert.deepEqual(puckMark(row({ state: "next", mark: { kind: "place", n: 2 } })), { text: "Next", sr: "Next" });
  assert.deepEqual(puckMark(row({ mark: { kind: "votes", n: 1 } })), { text: "1", sr: "1 vote" });
  assert.deepEqual(puckMark(row({ mark: { kind: "votes", n: 0 } })), { text: "0", sr: "0 votes" });
  assert.deepEqual(puckMark(row({ mark: { kind: "turn", turns: [2, 5] } })), { text: "Turn 2", sr: "Turns 2, 5" });
  assert.deepEqual(puckMark(row({ queue: true, mark: { kind: "place", n: 3 } })), { text: "#3", sr: "Number 3 in the queue" });
  assert.deepEqual(puckMark(row({ state: "stage", mark: { kind: "seat", n: 2 } })), { text: "", sr: "On stage, Seat 2 of 4" });
  assert.deepEqual(puckMark(row({ mark: { kind: "seat", n: 2 } })), { text: "Seat 2", sr: "Seat 2 of 4" });
  assert.equal(puckMark(row()), null);
});
