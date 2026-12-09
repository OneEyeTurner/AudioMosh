import { test } from "node:test";
import assert from "node:assert/strict";
import {
  PRESETS, chipSub, countNote, countdown, letter, letterAt, letters, pausedWord, pips, preset, presetOf, roundSummary, ruleSentence, scheme, slotLabel, slotOf, slotWords, slotsOf,
  resetToast, songs, stageLine, statusSentence, timeLeft, timePct, turnToast, turnWords, unitNoun,
} from "./turns.ts";

const played = (member, slots = 1, marks = []) => ({ member, slots, marks });
const song = { kind: "song" };
const rule = (over = {}) => ({ blocks: [{ member: 0, slots: 1 }, { member: 1, slots: 1 }], follows: "inTurn", each: 1, shuffle: false, slot: song, longSongMs: 600_000, ...over });
const turns = (over = {}) => ({
  rule: rule(), next: null, round: 4, now: [played(0, 3, ["ended"]), played(1)], at: 0, past: [], order: [0, 1],
  onStage: 0, nextKey: { member: 1, source: 255 }, marked: 1, slotsLeft: 2, phase: "playing", turnTimeMs: null, timeLeftMs: null, ...over,
});
const block = (member, slots = 1) => ({ member, slots });
const names = ["Ada", "Bo", "Cy"];
const name = (m) => names[m];

test("slotsOf: marks, the slot on stage and the slots to come, in play order", () => {
  const s = slotsOf([played(0, 3, ["ended", "passed"]), played(1, 2)], 0);
  assert.deepEqual(s.map((x) => x.state), ["done", "done", "now", "plan", "plan"]);
  assert.deepEqual(s.map((x) => x.mark), ["ended", "passed", null, null, null]);
  assert.deepEqual(s.map((x) => x.opensBlock), [true, false, false, true, false]);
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

test("countdown rounds up so a turn with time left never reads 0:00", () => {
  assert.equal(countdown(24_001), "0:25");
  assert.equal(countdown(60_000), "1:00");
  assert.equal(countdown(0), "0:00");
  assert.equal(countdown(-5), "0:00");
});

test("timeLeft counts down from when the view arrived, and is 0 while finishing", () => {
  const t = turns({ rule: rule({ slot: { kind: "time", ms: 30_000, cut: true } }), turnTimeMs: 60_000, timeLeftMs: 40_000 });
  assert.equal(timeLeft(t, 1000, 1000), 40_000);
  assert.equal(timeLeft(t, 1000, 11_000), 30_000);
  assert.equal(timeLeft(t, 1000, 99_000), 0);
  assert.equal(timeLeft({ ...t, phase: "finishing" }, 1000, 1000), 0);
  assert.equal(timeLeft({ ...t, timeLeftMs: null }, 1000, 1000), 0);
  assert.equal(timePct(t, 15_000), 75);
  assert.equal(timePct({ ...t, turnTimeMs: null }, 0), 0);
});

test("turnWords: song n of m, or the time left, or time's up", () => {
  assert.equal(turnWords(turns(), 0), "song 2 of 3");
  assert.equal(turnWords(turns({ marked: 9 }), 0), "song 3 of 3");
  const timed = turns({ rule: rule({ slot: { kind: "time", ms: 30_000, cut: false } }) });
  assert.equal(turnWords(timed, 24_000), "0:24 left");
  assert.equal(turnWords({ ...timed, phase: "finishing" }, 0), "time's up");
});

test("pips: filled for songs that ended, the song on stage ringed", () => {
  assert.deepEqual(pips(turns()), ["on", "cur", "off"]);
  assert.deepEqual(pips(turns({ marked: 0 })), ["cur", "off", "off"]);
});

test("stageLine: whose turn it is, and how far", () => {
  assert.equal(stageLine(turns(), "Ada", 0), "Ada's turn · song 2 of 3");
  const timed = turns({ rule: rule({ slot: { kind: "time", ms: 30_000, cut: false } }) });
  assert.equal(stageLine(timed, "Ada", 24_000), "Ada's turn · 0:24 left");
  assert.equal(stageLine({ ...timed, phase: "finishing" }, "Ada", 0), "Ada's turn · Next · after this song");
});

test("statusSentence: one sentence, with the saved sequence while one waits", () => {
  assert.equal(statusSentence(turns(), "Ada", "Bo", 0), "Round 4. Ada's turn, song 2 of 3. Next: Bo.");
  assert.equal(statusSentence(turns({ next: rule() }), "Ada", null, 0), "Round 4. Ada's turn, song 2 of 3. The saved sequence plays from the next round.");
  assert.equal(statusSentence(turns({ phase: "idle", onStage: null }), null, null, 0), "Round 4. The stage is empty. The first member in the sequence to share or queue starts a turn.");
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

test("pausedWord: in round robin a paused song says when the turn passes; in every other mode it says Paused", () => {
  assert.equal(pausedWord(turns()), "Paused · passes at 0:30");
  assert.equal(pausedWord(null), "Paused");
});

test("countNote: a share with no song counts one every 4 min, and a long song is cut at the limit", () => {
  const t = turns();
  assert.equal(countNote(t, true, false, null), "No song shown: counts a song every 4 min");
  assert.equal(countNote(t, true, true, 300_000), null, "a share that shows its song counts by it");
  assert.equal(countNote(t, false, true, 1_800_000), "Cut at 10 min (long-song limit)");
  assert.equal(countNote(turns({ rule: rule({ longSongMs: 300_000 }) }), true, true, 1_800_000), "Cut at 5 min (long-song limit)");
  assert.equal(countNote(t, false, true, 600_000), null, "a song as long as the limit plays out");
  assert.equal(countNote(t, false, true, null), null, "an unknown length says nothing");
  const timed = (cut) => turns({ rule: rule({ slot: { kind: "time", ms: 60_000, cut } }) });
  assert.equal(countNote(timed(false), true, false, null), null, "time slots move on the time, song or not");
  assert.equal(countNote(timed(false), false, true, 1_800_000), "Cut at 10 min (long-song limit)", "the song may finish, up to the limit");
  assert.equal(countNote(timed(true), false, true, 1_800_000), null, "the cut ends it when the time is up");
});

test("resetToast: the host hears when the last member of its sequence leaves", () => {
  const said = "Everyone in the sequence left, so it is In turn again.";
  const custom = rule({ follows: null, blocks: [block(1, 2), block(2)] });
  const inTurn = rule({ blocks: [block(0)] });
  const before = turns({ rule: custom, order: [0, 1, 2] });
  const left = turns({ rule: inTurn, order: [0] });
  assert.equal(resetToast(before, left, 0, 0), said);
  assert.equal(resetToast(before, left, 1, 0), null, "a guest gets none");
  assert.equal(resetToast(before, turns({ rule: inTurn, order: [0, 1, 2] }), 0, 0), null, "the host saved In turn itself");
  assert.equal(resetToast(before, turns({ rule: rule({ follows: null, blocks: [block(1, 2)] }), order: [0, 1] }), 0, 0), null, "one member of the sequence is still here");
  assert.equal(resetToast(turns({ next: custom, order: [0, 1, 2] }), turns({ next: inTurn, order: [0] }), 0, 0), said, "the saved change for next round emptied");
  assert.equal(resetToast(turns({ round: 1, next: custom, order: [0, 1, 2] }), turns({ round: 2, rule: inTurn, next: null, order: [0] }), 0, 0), said, "the saved change emptied as the round rolled");
  assert.equal(resetToast(turns({ round: 1, next: custom, order: [0, 1, 2] }), turns({ round: 2, rule: custom, next: null, order: [0, 1, 2] }), 0, 0), null, "the round rolled into the saved change");
  assert.equal(resetToast(turns({ round: 1, next: custom, order: [0, 1, 2] }), turns({ round: 1, rule: inTurn, next: null, order: [0] }), 0, 0), null, "no roll: the host's own save on an unplayed round took the saved change");
  assert.equal(resetToast(left, left, 0, 0), null, "edge only");
  assert.equal(resetToast(null, left, 0, 0), null, "a first view is no edge");
  assert.equal(resetToast(before, null, 0, 0), null, "the room left round robin");
});

const order = [0, 1, 2, 3, 4];
const row = (...pairs) => ({ blocks: pairs.map(([member, slots]) => block(member, slots)) });

test("letters spell the blocks, and past 16 slots count them", () => {
  assert.equal(letters(row([0, 3], [1, 1], [2, 2], [0, 1], [3, 1]), [0, 1, 2, 3]), "AAA B CC A D");
  assert.equal(letters(row([0, 1], [1, 1], [2, 1]), order), "A B C");
  assert.equal(letters(row([0, 9], [1, 9], [2, 9]), order), "A×9 B×9 C×9");
  assert.equal(letters(row([0, 8], [1, 8]), order), "AAAAAAAA BBBBBBBB", "16 slots still spell out");
  assert.equal(letters(row([0, 8], [1, 8], [2, 1]), order), "A×8 B×8 C", "17 slots count, and one slot is its letter");
  assert.equal(letters(row([4, 2], [1, 1]), [1, 0, 2]), "?? A", "a member outside the order has no letter");
  assert.equal(letters(row(), order), "");
  assert.equal(letters(row([7, 1], [0, 1]), [7, 0]), "A B");
});

test("the chip's scheme: ABAB, ABBA, Shuffle, or the Custom letters while they fit", () => {
  const follow = (follows, shuffle = false) => ({ blocks: [], follows, shuffle });
  assert.equal(scheme(follow("inTurn"), order), "ABAB");
  assert.equal(scheme(follow("snake"), order), "ABBA");
  assert.equal(scheme(follow("inTurn", true), order), "Shuffle");
  assert.equal(scheme({ ...row([0, 3], [1, 1], [2, 2], [0, 1], [3, 1]), follows: null, shuffle: false }, [0, 1, 2, 3]), "AAA B CC A D");
  assert.equal(scheme({ ...row([0, 1], [1, 1], [2, 1]), follows: null, shuffle: false }, order), "A B C");
  assert.equal(scheme({ ...row([0, 4], [1, 4], [2, 3], [3, 1]), follows: null, shuffle: false }, order), "Custom", "AAAA BBBB CCC D is 15 characters");
  assert.equal(scheme({ ...row([0, 4], [1, 4], [2, 2], [3, 1]), follows: null, shuffle: false }, order), "AAAA BBBB CC D", "14 characters fit");
  assert.equal(scheme({ ...row([0, 9], [1, 9]), follows: null, shuffle: false }, order), "A×9 B×9");
  assert.equal(scheme({ ...row([0, 2], [1, 1]), follows: null, shuffle: true }, order), "Shuffle", "Shuffle each round decides the play order");
});

test("the presets: one table, and a rule is the preset it follows", () => {
  assert.deepEqual(PRESETS.map((p) => p.id), ["inTurn", "snake", "shuffle"]);
  assert.deepEqual([preset("shuffle").follows, preset("shuffle").shuffle], ["inTurn", true]);
  const is = (follows, shuffle) => presetOf({ follows, shuffle })?.id ?? null;
  assert.deepEqual([is("inTurn", false), is("inTurn", true), is("snake", false), is(null, false), is(null, true)], ["inTurn", "shuffle", "snake", null, null]);
  assert.equal(is("snake", true), "snake", "a snake room keeps its preset whatever the switch says");
});

test("letters name slots A, B, C in the room's join order", () => {
  assert.deepEqual([letterAt(0), letterAt(2)], ["A", "C"]);
  assert.deepEqual([letter(5, [3, 5]), letter(9, [3, 5])], ["B", "?"]);
});

test("songs and slots agree with their count", () => {
  assert.deepEqual([songs(1), songs(3)], ["1 song", "3 songs"]);
  assert.deepEqual([unitNoun("song", 1), unitNoun("time", 1), unitNoun("time", 2)], ["song", "slot", "slots"]);
});

test("slotOf: the slot on stage is the first unmarked one, never past its block", () => {
  assert.deepEqual(slotOf(turns()), { n: 2, of: 3 });
  assert.deepEqual(slotOf(turns({ marked: 9 })), { n: 3, of: 3 });
  assert.deepEqual(slotOf(turns({ now: [], marked: 0 })), { n: 1, of: 1 });
});
