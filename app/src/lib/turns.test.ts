// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { chipSub, clock, pips, roundSummary, ruleSentence, slotLabel, slotWords, slotsOf, stageLine, statusSentence, timeLeft, timePct, turnToast, turnWords } from "./turns.ts";

const played = (member, slots = 1, marks = []) => ({ member, slots, marks });
const song = { kind: "song" };
const rule = (over = {}) => ({ blocks: [{ member: 0, slots: 1 }, { member: 1, slots: 1 }], follows: "inTurn", each: 1, shuffle: false, slot: song, longSongMs: 600_000, ...over });
const turns = (over = {}) => ({
  rule: rule(), next: null, round: 4, now: [played(0, 3, ["ended"]), played(1)], at: 0, past: [], order: [0, 1],
  onStage: 0, nextUp: 1, songsDone: 1, slotsLeft: 2, idle: false, finishing: false, turnMs: null, timeLeftMs: null, ...over,
});
const names = ["Ada", "Bo", "Cy"];
const name = (m) => names[m];

test("slotsOf: marks, the slot on stage and the slots to come, in play order", () => {
  const s = slotsOf([played(0, 3, ["ended", "passed"]), played(1, 2)], 0);
  assert.deepEqual(s.map((x) => x.state), ["done", "done", "now", "plan", "plan"]);
  assert.deepEqual(s.map((x) => x.mark), ["ended", "passed", null, null, null]);
  assert.deepEqual(s.map((x) => x.first), [true, false, false, true, false]);
  assert.deepEqual(s.map((x) => x.place), [1, 2, 3, 4, 5]);
});

test("slotsOf: with nothing on stage, or in a past round, no slot is Now", () => {
  assert.ok(slotsOf([played(0, 2)], null).every((x) => x.state === "plan"));
  assert.ok(slotsOf([played(0, 2, ["ended", "ended"])], 0).every((x) => x.state === "done"));
});

test("slotsOf: a later block is Now only when it is the one at", () => {
  const s = slotsOf([played(0, 1, ["ended"]), played(1, 2, ["skipped"]), played(2)], 1);
  assert.deepEqual(s.map((x) => x.state), ["done", "done", "now", "plan"]);
});

test("slotLabel: member, place and state, in words", () => {
  const s = slotsOf([played(0, 2, ["ended"]), played(1, 2, ["passed"]), played(null, 1, ["left"])], 0);
  assert.equal(slotLabel(s[0], 5, name), "Slot 1 of 5, Ada, song ended.");
  assert.equal(slotLabel(s[1], 5, name), "Slot 2 of 5, Ada, on stage now.");
  assert.equal(slotLabel(s[2], 5, name), "Slot 3 of 5, Bo, passed.");
  assert.equal(slotLabel(s[3], 5, name), "Slot 4 of 5, Bo, still to come.");
  assert.equal(slotLabel(s[4], 5, name), "Slot 5 of 5, a member who left, left the room.");
});

test("roundSummary names the round, the slot on stage and who is next", () => {
  const s = slotsOf([played(0, 63), played(1)], 0);
  assert.equal(roundSummary(4, s, "Ada", "Bo"), "Round 4, 64 slots, slot 1 of 64, Ada now, Bo next.");
  assert.equal(roundSummary(2, slotsOf([played(0, 2)], null), null, null), "Round 2, 2 slots.");
  assert.equal(roundSummary(2, slotsOf([played(0, 2)], null), null, "Bo"), "Round 2, 2 slots, Bo next.");
});

test("clock rounds up so a turn with time left never reads 0:00", () => {
  assert.equal(clock(24_001), "0:25");
  assert.equal(clock(60_000), "1:00");
  assert.equal(clock(0), "0:00");
  assert.equal(clock(-5), "0:00");
});

test("timeLeft counts down from when the view arrived, and is 0 while finishing", () => {
  const t = turns({ rule: rule({ slot: { kind: "time", ms: 30_000, cut: true } }), turnMs: 60_000, timeLeftMs: 40_000 });
  assert.equal(timeLeft(t, 1000, 1000), 40_000);
  assert.equal(timeLeft(t, 1000, 11_000), 30_000);
  assert.equal(timeLeft(t, 1000, 99_000), 0);
  assert.equal(timeLeft({ ...t, finishing: true }, 1000, 1000), 0);
  assert.equal(timeLeft({ ...t, timeLeftMs: null }, 1000, 1000), 0);
  assert.equal(timePct(t, 15_000), 75);
  assert.equal(timePct({ ...t, turnMs: null }, 0), 0);
});

test("turnWords: song n of m, or the time left, or time's up", () => {
  assert.equal(turnWords(turns(), 0), "song 2 of 3");
  assert.equal(turnWords(turns({ songsDone: 9 }), 0), "song 3 of 3");
  const timed = turns({ rule: rule({ slot: { kind: "time", ms: 30_000, cut: false } }) });
  assert.equal(turnWords(timed, 24_000), "0:24 left");
  assert.equal(turnWords({ ...timed, finishing: true }, 0), "time's up");
});

test("pips: filled for songs that ended, the song on stage ringed", () => {
  assert.deepEqual(pips(turns()), ["on", "cur", "off"]);
  assert.deepEqual(pips(turns({ songsDone: 0 })), ["cur", "off", "off"]);
});

test("stageLine: whose turn it is, and how far", () => {
  assert.equal(stageLine(turns(), "Ada", 0), "Ada's turn · song 2 of 3");
  const timed = turns({ rule: rule({ slot: { kind: "time", ms: 30_000, cut: false } }) });
  assert.equal(stageLine(timed, "Ada", 24_000), "Ada's turn · 0:24 left");
  assert.equal(stageLine({ ...timed, finishing: true }, "Ada", 0), "Ada's turn · Next · after this song");
});

test("statusSentence: one sentence, with the saved sequence while one waits", () => {
  assert.equal(statusSentence(turns(), "Ada", "Bo", 0), "Round 4. Ada's turn, song 2 of 3. Next: Bo.");
  assert.equal(statusSentence(turns({ next: rule() }), "Ada", null, 0), "Round 4. Ada's turn, song 2 of 3. The saved sequence plays from the next round.");
  assert.equal(statusSentence(turns({ idle: true, onStage: null }), null, null, 0), "Round 4. The stage is empty. The first member in the sequence to share or queue starts a turn.");
});

test("slotWords: songs or time for the turn, from the preset's count", () => {
  assert.equal(slotWords(rule()), "1 song");
  assert.equal(slotWords(rule({ each: 2 })), "2 songs");
  assert.equal(slotWords(rule({ slot: { kind: "time", ms: 30_000, cut: true } })), "30 s");
  assert.equal(slotWords(rule({ each: 2, slot: { kind: "time", ms: 60_000, cut: true } })), "2 min");
  assert.equal(slotWords(rule({ follows: null, each: 3 })), "1 song", "a Custom sequence names one slot");
});

test("chipSub: the scheme and the slot words, from the saved sequence", () => {
  assert.equal(chipSub(turns()), "ABAB · 1 song");
  assert.equal(chipSub(turns({ rule: rule({ follows: "snake", each: 2 }) })), "ABBA · 2 songs");
  assert.equal(chipSub(turns({ rule: rule({ shuffle: true }) })), "Shuffle · 1 song");
  const custom = rule({ follows: null, blocks: [{ member: 0, slots: 3 }, { member: 1, slots: 1 }, { member: 2, slots: 2 }], slot: { kind: "time", ms: 30_000, cut: true } });
  assert.equal(chipSub(turns({ rule: custom, order: [0, 1, 2] })), "AAA B CC · 30 s");
  assert.equal(chipSub(turns({ rule: rule({ follows: "snake" }), next: custom, order: [0, 1, 2] })), "AAA B CC · 30 s", "a saved change shows at once");
  const long = rule({ follows: null, blocks: [0, 1, 2, 3].flatMap((m) => [{ member: m, slots: 4 }]) });
  assert.equal(chipSub(turns({ rule: long, order: [0, 1, 2, 3] })), "Custom · 1 song", "past 14 letters it says Custom");
});

test("ruleSentence says the rule once", () => {
  assert.equal(ruleSentence(turns({ rule: rule({ each: 2 }) }), "AABB"), "Each member plays 2 songs a turn, in turn.");
  assert.equal(ruleSentence(turns({ rule: rule({ follows: "snake" }) }), "AB"), "Each member plays 1 song a turn, forward, then back.");
  assert.equal(ruleSentence(turns({ rule: rule({ follows: null, shuffle: true }) }), "AAA B"), "The host built a sequence, AAA B. Each letter is one song. The blocks play in a new order each round.");
});

test("turnToast: only when the turn becomes mine, and it says what plays", () => {
  const before = turns({ onStage: 1 });
  const mine = turns({ onStage: 0 });
  const label = (id) => (id === 3 ? "Spotify" : null);
  assert.equal(turnToast(before, mine, 0, { member: 0, source: 255 }, label), "Your turn: your queue plays now.");
  assert.equal(turnToast(before, mine, 0, { member: 0, source: 3 }, label), "Your turn: Spotify is on stage.");
  assert.equal(turnToast(mine, mine, 0, { member: 0, source: 255 }, label), null, "edge only");
  assert.equal(turnToast(before, turns({ onStage: 2 }), 0, { member: 2, source: 0 }, label), null, "not my turn");
  assert.equal(turnToast(null, mine, 0, { member: 0, source: 255 }, label), null, "a first view is no edge");
  assert.equal(turnToast(before, mine, 0, null, label), null);
});
