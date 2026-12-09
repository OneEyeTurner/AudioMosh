// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { letters, readyRows, scheme } from "./ready.ts";

const Q = 255;
// Me (0), Bo (1) with a share and a queue, Cy (2) with a share, Di (3) with a queue only.
const view = (over = {}) => ({
  me: 0,
  mode: { kind: "open" },
  stage: null,
  members: [
    { idx: 0, name: "Ada", away: false, vote: null, sources: [] },
    { idx: 1, name: "Bo", away: false, vote: null, sources: [{ id: 0, label: "Spotify" }] },
    { idx: 2, name: "Cy", away: false, vote: null, sources: [{ id: 0, label: "Firefox" }, { id: 1, label: "mpv" }] },
    { idx: 3, name: "Di", away: false, vote: null, sources: [] },
  ],
  queue: [{ id: 10, owner: 3 }, { id: 11, owner: 1 }, { id: 12, owner: 3 }, { id: 13, owner: 0 }],
  ...over,
});
const withMembers = (patch) => (v) => ({ ...v, members: v.members.map((m) => ({ ...m, ...(patch[m.idx] ?? {}) })) });
const ids = (rows) => rows.map((r) => `${r.member}:${r.source}`);
const at = (rows, m, s) => rows.find((r) => r.member === m && r.source === s);

test("a member's shares come first, then their queue, in member order", () => {
  const rows = readyRows(view());
  assert.deepEqual(ids(rows), ["0:255", "1:0", "1:255", "2:0", "2:1", "3:255"]);
  assert.deepEqual(rows.map((r) => r.queue), [true, false, true, false, false, true]);
});

test("a published queue source is not a share, and an empty queue has no row", () => {
  const v = withMembers({ 1: { sources: [{ id: 0, label: "Spotify" }, { id: Q, label: "Queue" }] } })(view({ queue: [{ id: 11, owner: 1 }] }));
  assert.deepEqual(ids(readyRows(v)), ["1:0", "1:255", "2:0", "2:1"]);
  assert.deepEqual(ids(readyRows(view({ queue: [] }))), ["1:0", "2:0", "2:1"], "nobody queued: only the shares");
});

test("Open mode: a take button on every row, named as the Put on stage buttons were", () => {
  const rows = readyRows(view({ stage: { member: 1, source: 0 } }));
  assert.deepEqual(at(rows, 1, 0).play, { kind: "take", disabled: true, name: "Put Spotify on stage", title: "Put on stage" }, "the row on stage cannot be taken again");
  assert.equal(at(rows, 2, 0).play.disabled, false);
  assert.equal(at(rows, 2, 0).play.name, "Put Firefox on stage");
  assert.equal(at(rows, 0, Q).play.name, "Put your queue on stage", "my queue");
  assert.equal(at(rows, 3, Q).play.name, "Put Di's queue on stage", "a friend's queue");
  assert.equal(at(rows, 1, 0).state, "stage");
  assert.equal(at(rows, 2, 0).state, "live");
  assert.equal(at(rows, 3, Q).state, null, "a queue off stage has no state");
  assert.ok(rows.every((r) => r.mark === null), "Open mode marks nothing");
});

test("a queue whose owner is away cannot be taken or voted for, a share can", () => {
  const away = withMembers({ 3: { away: true }, 2: { away: true } });
  const rows = readyRows(away(view()));
  assert.deepEqual(at(rows, 3, Q).play, { kind: "take", disabled: true, name: "Put Di's queue on stage", title: "Di is away" });
  assert.equal(at(rows, 2, 0).play.disabled, false, "an away member's share stays: the room drops it itself");
  const elected = readyRows(away(view({ mode: { kind: "elected" } })));
  assert.deepEqual(at(elected, 3, Q).play, { kind: "vote", pressed: false, disabled: true, name: "Vote for Di's queue", title: "Di is away" });
  const voted = readyRows(away(view({ mode: { kind: "elected" }, members: view().members.map((m) => ({ ...m, away: m.idx === 3, vote: m.idx === 0 ? { member: 3, source: Q } : null })) })));
  assert.deepEqual(at(voted, 3, Q).play, { kind: "vote", pressed: true, disabled: false, name: "Vote for Di's queue", title: "Di is away" }, "a standing vote can still be taken back");
});

test("Elected: each row counts its votes, and my vote shows pressed", () => {
  const votes = { 0: { member: 1, source: 0 }, 1: { member: 1, source: 0 }, 2: { member: 3, source: Q } };
  const v = view({ mode: { kind: "elected" }, members: view().members.map((m) => ({ ...m, vote: votes[m.idx] ?? null })) });
  const rows = readyRows(v);
  assert.deepEqual(at(rows, 1, 0).mark, { kind: "votes", n: 2 });
  assert.deepEqual(at(rows, 3, Q).mark, { kind: "votes", n: 1 });
  assert.deepEqual(at(rows, 2, 0).mark, { kind: "votes", n: 0 });
  assert.deepEqual(at(rows, 1, 0).play, { kind: "vote", pressed: true, disabled: false, name: "Vote for Spotify", title: "Remove vote" });
  assert.deepEqual(at(rows, 0, Q).play, { kind: "vote", pressed: false, disabled: false, name: "Vote for your queue", title: "Vote" });
  assert.ok(rows.every((r) => r.state !== "next"), "no Next in Elected");
});

test("Round robin with no turns (a 0.4.0 host): a turn for each member with a live share, Next after the stage, wrapping", () => {
  const rr = { kind: "roundRobin", turnMs: 30000 };
  let rows = readyRows(view({ mode: rr, stage: { member: 1, source: 0 } }));
  assert.deepEqual(ids(rows), ["1:0", "2:0", "2:1"], "Round robin plays no queue");
  assert.deepEqual(rows.map((r) => r.mark), [{ kind: "turn", n: 1, turns: [1] }, { kind: "turn", n: 2, turns: [2] }, null], "the lowest share takes a member's turn");
  assert.deepEqual(rows.map((r) => r.state), ["stage", "next", "live"]);
  assert.ok(rows.every((r) => r.play === null), "no buttons in Round robin");
  rows = readyRows(view({ mode: rr, stage: { member: 2, source: 0 } }));
  assert.deepEqual(rows.map((r) => r.state), ["next", "stage", "live"], "after the last member the turn wraps to the first");
});

test("Round robin leaves an away member out of the turns, as the host does (a 0.4.0 host)", () => {
  const rr = { kind: "roundRobin", turnMs: 30000 };
  const rows = readyRows(withMembers({ 2: { away: true } })(view({ mode: rr, stage: { member: 1, source: 0 } })));
  assert.equal(at(rows, 2, 0).mark, null);
  assert.equal(at(rows, 2, 0).state, "live");
  assert.equal(at(rows, 1, 0).state, "stage", "alone in the turns: nobody is next");
  assert.ok(rows.every((r) => r.state !== "next"));
});

test("Queue mode: a queue's place is its first song's place in the room's queue, and Next follows the head", () => {
  const v = view({ mode: { kind: "queue" }, stage: { member: 3, source: Q } });
  const rows = readyRows(v);
  assert.deepEqual(at(rows, 3, Q).mark, { kind: "place", n: 1 });
  assert.deepEqual(at(rows, 1, Q).mark, { kind: "place", n: 2 });
  assert.deepEqual(at(rows, 0, Q).mark, { kind: "place", n: 4 });
  assert.equal(at(rows, 3, Q).state, "stage");
  assert.equal(at(rows, 1, Q).state, "next", "the second entry's owner plays after the head");
  assert.equal(at(rows, 0, Q).state, null);
  assert.equal(at(rows, 1, 0).state, "live", "a share is only live: the room plays the queue");
  assert.equal(at(rows, 1, 0).mark, null);
  assert.ok(rows.every((r) => r.play === null));
});

test("Queue mode: nobody is next when the second song is the head owner's too", () => {
  const rows = readyRows(view({ mode: { kind: "queue" }, stage: { member: 3, source: Q }, queue: [{ id: 10, owner: 3 }, { id: 12, owner: 3 }] }));
  assert.ok(rows.every((r) => r.state !== "next"));
});

test("a queue row lists its songs, by place in its owner's queue and, in Queue mode, in the room's", () => {
  assert.deepEqual(at(readyRows(view()), 3, Q).tracks, [{ id: 10, place: 1 }, { id: 12, place: 2 }]);
  assert.deepEqual(at(readyRows(view({ mode: { kind: "queue" } })), 3, Q).tracks, [{ id: 10, place: 1 }, { id: 12, place: 3 }]);
  assert.deepEqual(at(readyRows(view()), 1, 0).tracks, [], "a share has no songs");
});

test("my own queue gets a row, a play button and no Solo", () => {
  const rows = readyRows(view({ stage: { member: 0, source: Q } }));
  const mine = at(rows, 0, Q);
  assert.equal(mine.state, "stage");
  assert.deepEqual(mine.tracks, [{ id: 13, place: 1 }]);
  assert.equal(mine.solo, false);
  assert.equal(at(readyRows(view({ queue: [] })), 0, Q), undefined, "no songs: no row");
});

test("Solo is offered on a friend's published source only", () => {
  const v = withMembers({ 1: { sources: [{ id: 0, label: "Spotify" }, { id: Q, label: "Queue" }] } })(view());
  const rows = readyRows(v);
  assert.equal(at(rows, 1, 0).solo, true);
  assert.equal(at(rows, 1, Q).solo, true, "a queue the owner published");
  assert.equal(at(rows, 3, Q).solo, false, "a queue nobody publishes has no stream");
  assert.equal(at(rows, 0, Q).solo, false);
});

// Round robin with turns. Ada (0) has a queue and no share; Bo (1) a share and a queue; Cy (2) two
// shares; Di (3) a queue. The room's join order is Ada, Bo, Cy, Di: A, B, C, D.
const block = (member, slots = 1) => ({ member, slots });
const played = (member, slots = 1, marks = []) => ({ member, slots, marks });
const song = { kind: "song" };
const rule = (blocks, over = {}) => ({ blocks, follows: null, each: 1, shuffle: false, slot: song, longSongMs: 600_000, ...over });
const turnsOf = (now, over = {}) => ({
  rule: rule(now.filter((p) => p.member !== null).map((p) => block(p.member, p.slots))),
  next: null,
  round: 1,
  now,
  at: 0,
  past: [],
  order: [0, 1, 2, 3],
  onStage: now[0]?.member ?? null,
  nextUp: null,
  songsDone: 0,
  slotsLeft: now[0]?.slots ?? 0,
  idle: false,
  finishing: false,
  turnMs: null,
  timeLeftMs: null,
  ...over,
});
const rrView = (turns, over = {}) => view({ mode: { kind: "roundRobin", turnMs: 30000 }, turns, ...over });

test("Round robin with turns: a row shows the turn number, and a member with two blocks both", () => {
  // A B C A: Ada has turns 1 and 4.
  const t = turnsOf([played(0), played(1), played(2), played(0)], { nextUp: 1 });
  const rows = readyRows(rrView(t, { stage: { member: 0, source: Q } }));
  assert.deepEqual(at(rows, 0, Q).mark, { kind: "turn", n: 1, turns: [1, 4] });
  assert.deepEqual(at(rows, 1, 0).mark, { kind: "turn", n: 2, turns: [2] });
  assert.deepEqual(at(rows, 2, 1).mark, { kind: "turn", n: 3, turns: [3] }, "every row of a member carries their turns");
  assert.deepEqual(at(rows, 2, 0).mark, at(rows, 2, 1).mark);
});

test("Round robin with turns: a member with a queue and a share has both rows with the same turns", () => {
  const t = turnsOf([played(1), played(2)]);
  const rows = readyRows(rrView(t));
  assert.deepEqual(at(rows, 1, 0).mark, { kind: "turn", n: 1, turns: [1] });
  assert.deepEqual(at(rows, 1, Q).mark, { kind: "turn", n: 1, turns: [1] });
});

test("Round robin with turns: the count skips blocks of members who left", () => {
  const t = turnsOf([played(null, 1, ["left"]), played(1), played(null, 2, ["ended", "left"]), played(2)]);
  const rows = readyRows(rrView(t));
  assert.deepEqual(at(rows, 1, 0).mark.turns, [1]);
  assert.deepEqual(at(rows, 2, 0).mark.turns, [2]);
});

test("Round robin with turns: a played block still shows its turn", () => {
  const t = turnsOf([played(0, 1, ["ended"]), played(1)], { at: 1, onStage: 1, nextUp: 0 });
  const rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.deepEqual(at(rows, 0, Q).mark, { kind: "turn", n: 1, turns: [1] });
});

test("Round robin with turns: the row on stage says song 2 of 3", () => {
  const t = turnsOf([played(1, 3, ["ended"]), played(2)], { onStage: 1, songsDone: 1, slotsLeft: 2, nextUp: 2 });
  const rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 1, 0).state, "stage");
  assert.equal(at(rows, 1, 0).note, "song 2 of 3");
  assert.equal(at(rows, 1, Q).note, null, "the member's other row says nothing");
  assert.equal(at(rows, 1, Q).state, null);
});

test("Round robin with turns: Next is after this song on the last song, else in N songs", () => {
  let t = turnsOf([played(1, 2, ["ended"]), played(2)], { onStage: 1, songsDone: 1, slotsLeft: 1, nextUp: 2 });
  let rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 2, 0).state, "next");
  assert.equal(at(rows, 2, 0).note, "Next · after this song");
  t = turnsOf([played(1, 3), played(2)], { onStage: 1, songsDone: 0, slotsLeft: 3, nextUp: 2 });
  rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 2, 0).note, "Next · in 3 songs");
  t = turnsOf([played(1, 3, ["ended"]), played(2)], { onStage: 1, songsDone: 1, slotsLeft: 2, nextUp: 2 });
  rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 2, 0).note, "Next · in 2 songs");
});

test("Round robin with turns: Next is on the queue when it has songs, else the first share", () => {
  const stage = { member: 2, source: 0 };
  let t = turnsOf([played(2), played(1)], { onStage: 2, nextUp: 1 });
  let rows = readyRows(rrView(t, { stage }));
  assert.equal(at(rows, 1, Q).state, "next", "Bo has songs queued");
  assert.equal(at(rows, 1, 0).state, "live");
  assert.equal(at(rows, 1, 0).note, null);
  rows = readyRows(rrView(t, { stage, queue: [{ id: 10, owner: 3 }] }));
  assert.equal(at(rows, 1, 0).state, "next", "no queue: the share");
  assert.equal(at(rows, 1, 0).note, "Next · after this song");
  t = turnsOf([played(1), played(2)], { onStage: 1, nextUp: 2 });
  rows = readyRows(rrView(t, { stage: { member: 1, source: Q } }));
  assert.equal(at(rows, 2, 0).state, "next", "the lowest share of a member with two");
  assert.equal(at(rows, 2, 1).state, "live");
});

test("Round robin with turns: nobody is next when nobody else is ready", () => {
  const t = turnsOf([played(1)], { onStage: 1, nextUp: null });
  const rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.ok(rows.every((r) => r.state !== "next"));
});

test("Round robin with turns: a member with no block is not in the sequence", () => {
  const t = turnsOf([played(1), played(2)], { onStage: 1, nextUp: 2 });
  const rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 3, Q).note, "Not in the sequence");
  assert.equal(at(rows, 3, Q).mark, null);
  assert.equal(at(rows, 0, Q).note, "Not in the sequence");
  assert.equal(at(rows, 1, Q).note, null, "a member in the sequence says nothing off stage");
});

test("Round robin with turns: a saved change counts at once, and a member added to it is in", () => {
  const t = turnsOf([played(1), played(2)], { onStage: 1, nextUp: 2, next: rule([block(1), block(2), block(3)]) });
  const rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 3, Q).note, null);
});

test("Round robin with turns: a queue row exists, and the stage row can be a queue", () => {
  const t = turnsOf([played(3), played(1)], { onStage: 3, nextUp: 1 });
  const rows = readyRows(rrView(t, { stage: { member: 3, source: Q } }));
  assert.ok(at(rows, 3, Q), "Round robin with turns plays queues");
  assert.equal(at(rows, 3, Q).state, "stage");
  assert.equal(at(rows, 3, Q).note, "song 1 of 1");
  assert.ok(rows.every((r) => r.play === null));
});

test("Round robin with time slots: the stage row names a slot only past the first, Next waits for the turn", () => {
  const timed = { kind: "time", ms: 30000, cut: false };
  let t = turnsOf([played(1, 2), played(2)], { onStage: 1, nextUp: 2, slotsLeft: 2, rule: rule([block(1, 2), block(2)], { slot: timed }) });
  let rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 1, 0).note, "slot 1 of 2");
  assert.equal(at(rows, 2, 0).note, "Next · after this turn");
  t = { ...t, finishing: true };
  rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 2, 0).note, "Next · after this song");
  t = turnsOf([played(1), played(2)], { onStage: 1, nextUp: 2, rule: rule([block(1), block(2)], { slot: timed }) });
  rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 1, 0).note, null, "a single timed slot has no count");
});

test("Round robin with turns: an idle stage has no note on the rows", () => {
  const t = turnsOf([played(1), played(2)], { onStage: null, idle: true, nextUp: null });
  const rows = readyRows(rrView(t));
  assert.equal(at(rows, 1, 0).state, "live");
  assert.equal(at(rows, 1, 0).note, null);
  assert.deepEqual(at(rows, 1, 0).mark, { kind: "turn", n: 1, turns: [1] });
});

test("no turns, no notes: the other modes and a 0.4.0 host's round robin carry none", () => {
  for (const r of [readyRows(view()), readyRows(view({ mode: { kind: "queue" } })), readyRows(view({ mode: { kind: "roundRobin", turnMs: 30000 }, turns: null }))]) {
    assert.ok(r.every((x) => x.note === null));
  }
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
