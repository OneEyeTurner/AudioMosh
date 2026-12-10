import { test } from "node:test";
import assert from "node:assert/strict";
import { noSong, readyRows, seatWords, splitWaiting, startingOwner, tookStage, wonWords } from "./ready.ts";

const Q = 255;
const view = (over = {}) => ({
  me: 0,
  mode: { kind: "open" },
  stage: null,
  turns: null,
  members: [
    { idx: 0, name: "Ada", away: false, vote: null, sources: [] },
    { idx: 1, name: "Bo", away: false, vote: null, sources: [{ id: 0, label: "Spotify" }] },
    { idx: 2, name: "Cy", away: false, vote: null, sources: [{ id: 0, label: "Firefox" }, { id: 1, label: "mpv" }] },
    { idx: 3, name: "Di", away: false, vote: null, sources: [] },
  ],
  queue: [{ id: 10, owner: 3 }, { id: 11, owner: 1 }, { id: 12, owner: 3 }, { id: 13, owner: 0 }],
  queueNext: null,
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
  assert.deepEqual(at(rows, 1, 0).mark, { kind: "votes", n: 2, voters: [0, 1], share: 2 / 3, tiesStage: false });
  assert.deepEqual(at(rows, 3, Q).mark, { kind: "votes", n: 1, voters: [2], share: 1 / 3, tiesStage: false });
  assert.deepEqual(at(rows, 2, 0).mark, { kind: "votes", n: 0, voters: [], share: 0, tiesStage: false });
  assert.deepEqual(at(rows, 1, 0).play, { kind: "vote", pressed: true, disabled: false, name: "Vote for Spotify", title: "Remove vote" });
  assert.deepEqual(at(rows, 0, Q).play, { kind: "vote", pressed: false, disabled: false, name: "Vote for your queue", title: "Vote" });
  assert.ok(rows.every((r) => r.state !== "next" && !r.mark.tiesStage), "no stage: nothing is the runner-up");
});

const elected = (stage, votes, patch = {}) =>
  withMembers(patch)(view({ mode: { kind: "elected" }, stage, members: view().members.map((m) => ({ ...m, vote: votes[m.idx] ?? null })) }));

test("Elected: the runner-up says Next, and one more vote takes it once it ties the stage", () => {
  const behind = readyRows(elected({ member: 1, source: 0 }, { 0: { member: 1, source: 0 }, 1: { member: 1, source: 0 }, 2: { member: 3, source: Q } }));
  assert.equal(at(behind, 3, Q).state, "next", "the most votes after the stage's");
  assert.equal(at(behind, 3, Q).mark.tiesStage, false, "one vote behind needs two to win: a tie keeps the stage");
  assert.equal(at(behind, 2, 0).state, "live", "no votes: not the runner-up");
  const tied = readyRows(elected({ member: 1, source: 0 }, { 0: { member: 1, source: 0 }, 1: { member: 1, source: 0 }, 2: { member: 2, source: 1 }, 3: { member: 2, source: 1 } }));
  assert.equal(at(tied, 2, 1).state, "next");
  assert.equal(at(tied, 2, 1).mark.tiesStage, true);
  assert.equal(at(tied, 1, 0).mark.tiesStage, false, "the stage needs nothing");
  const alone = readyRows(elected({ member: 1, source: 0 }, { 2: { member: 1, source: 0 } }));
  assert.ok(alone.every((r) => r.state !== "next" && !r.mark.tiesStage), "nothing else has a vote: no runner-up");
});

test("Elected: runners-up with the same votes go in the host's order, member then source", () => {
  const rows = readyRows(elected({ member: 1, source: 0 }, { 0: { member: 3, source: Q }, 1: { member: 2, source: 1 }, 2: { member: 2, source: 0 }, 3: { member: 1, source: 0 } }));
  assert.deepEqual(rows.filter((r) => r.state === "next").map((r) => `${r.member}:${r.source}`), ["2:0"]);
  assert.deepEqual(rows.filter((r) => r.mark.tiesStage).map((r) => `${r.member}:${r.source}`), ["2:0", "2:1", "3:255"], "a tie keeps the stage: each needs one more");
});

test("Elected: a vote for a queue that cannot play shows, and counts for nothing", () => {
  const votes = { 0: { member: 2, source: 0 }, 2: { member: 3, source: Q } };
  const rows = readyRows(elected({ member: 2, source: 0 }, votes, { 3: { away: true } }));
  assert.deepEqual(at(rows, 3, Q).mark, { kind: "votes", n: 1, voters: [2], share: 1 / 2, tiesStage: false }, "Di is away and her queue has not started");
  assert.notEqual(at(rows, 3, Q).state, "next");
  const started = readyRows(elected({ member: 2, source: 0 }, votes, { 3: { away: true, sources: [{ id: Q, label: "Queue" }] } }));
  assert.equal(at(started, 3, Q).state, "next", "a queue that plays keeps its votes while its owner is away");
  assert.equal(at(started, 3, Q).mark.tiesStage, true);
});

test("Round robin with no turns (a 0.4.0 host): a turn for each member with a live share, Next after the stage, wrapping", () => {
  const rr = { kind: "roundRobin", turnMs: 30000 };
  let rows = readyRows(view({ mode: rr, stage: { member: 1, source: 0 } }));
  const shares = rows.filter((r) => !r.queue);
  assert.deepEqual(shares.map((r) => r.mark), [{ kind: "turn", turns: [1] }, { kind: "turn", turns: [2] }, null], "the lowest share takes a member's turn");
  assert.deepEqual(shares.map((r) => r.state), ["stage", "next", "live"]);
  assert.ok(rows.every((r) => r.play === null), "no buttons in Round robin");
  assert.ok(rows.every((r) => !r.queue), "a 0.4.0 host's round robin plays no queue, so it lists none");
  rows = readyRows(view({ mode: rr, stage: { member: 2, source: 0 } }));
  assert.deepEqual(rows.filter((r) => !r.queue).map((r) => r.state), ["next", "stage", "live"], "after the last member the turn wraps to the first");
});

test("Round robin leaves an away member out of the turns, as the host does (a 0.4.0 host)", () => {
  const rr = { kind: "roundRobin", turnMs: 30000 };
  const rows = readyRows(withMembers({ 2: { away: true } })(view({ mode: rr, stage: { member: 1, source: 0 } })));
  assert.equal(at(rows, 2, 0).mark, null);
  assert.equal(at(rows, 2, 0).state, "live");
  assert.equal(at(rows, 1, 0).state, "stage", "alone in the turns: nobody is next");
  assert.ok(rows.every((r) => r.state !== "next"));
});

test("Queue mode: a queue's place is its first song's place in the room's queue, and Next is the room's next", () => {
  const v = view({ mode: { kind: "queue" }, stage: { member: 3, source: Q }, queueNext: { member: 1, source: Q } });
  const rows = readyRows(v);
  assert.deepEqual(at(rows, 3, Q).mark, { kind: "place", n: 1 });
  assert.deepEqual(at(rows, 1, Q).mark, { kind: "place", n: 2 });
  assert.deepEqual(at(rows, 0, Q).mark, { kind: "place", n: 4 });
  assert.equal(at(rows, 3, Q).state, "stage");
  assert.equal(at(rows, 1, Q).state, "next", "the room says the second entry's owner plays after the head");
  assert.equal(at(rows, 0, Q).state, null);
  assert.equal(at(rows, 1, 0).state, "live", "a share is only live: the room plays the queue");
  assert.equal(at(rows, 1, 0).mark, null);
  assert.ok(rows.every((r) => r.play === null));
});

test("Queue mode: nobody is next when the head's owner plays again", () => {
  const rows = readyRows(view({ mode: { kind: "queue" }, stage: { member: 3, source: Q }, queue: [{ id: 10, owner: 3 }, { id: 12, owner: 3 }], queueNext: { member: 3, source: Q } }));
  assert.ok(rows.every((r) => r.state !== "next"));
});

test("Queue mode: on the last song, the share the stage falls back to is Next", () => {
  const rows = readyRows(view({ mode: { kind: "queue" }, stage: { member: 3, source: Q }, queue: [{ id: 10, owner: 3 }], queueNext: { member: 2, source: 1 } }));
  assert.equal(at(rows, 2, 1).state, "next");
  assert.equal(at(rows, 2, 0).state, "live");
});

test("a queue row lists its songs, by place in its owner's queue and, in Queue mode, in the room's", () => {
  assert.deepEqual(at(readyRows(view()), 3, Q).tracks, [{ id: 10, place: 1 }, { id: 12, place: 2 }]);
  assert.deepEqual(at(readyRows(view({ mode: { kind: "queue" } })), 3, Q).tracks, [{ id: 10, place: 1 }, { id: 12, place: 3 }]);
  assert.deepEqual(at(readyRows(view()), 1, 0).tracks, [], "a share has no songs");
});

test("my own queue gets a row and a play button", () => {
  const rows = readyRows(view({ stage: { member: 0, source: Q } }));
  const mine = at(rows, 0, Q);
  assert.equal(mine.state, "stage");
  assert.deepEqual(mine.tracks, [{ id: 13, place: 1 }]);
  assert.equal(mine.play.kind, "take");
  assert.equal(at(readyRows(view({ queue: [] })), 0, Q), undefined, "no songs: no row");
});

test("Multi: every seat is on stage with its number, and only my own sources get Join", () => {
  const me = withMembers({ 0: { sources: [{ id: 2, label: "Firefox" }] } });
  const seats = [{ key: { member: 2, source: 1 } }, { key: { member: 0, source: Q } }];
  const rows = readyRows(me(view({ mode: { kind: "multi" }, stage: seats[0].key, seats })));
  assert.deepEqual(ids(rows), ["0:2", "0:255", "1:0", "1:255", "2:0", "2:1", "3:255"], "queues have rows, as in Open");
  assert.deepEqual([at(rows, 2, 1).state, at(rows, 2, 1).mark], ["stage", { kind: "seat", n: 1 }]);
  assert.deepEqual([at(rows, 0, Q).state, at(rows, 0, Q).mark], ["stage", { kind: "seat", n: 2 }]);
  assert.deepEqual([at(rows, 1, 0).state, at(rows, 1, 0).mark], ["live", null]);
  assert.deepEqual(at(rows, 0, 2).play, { kind: "seat", name: "Firefox" });
  assert.deepEqual(at(rows, 0, Q).play, { kind: "seat", name: "your queue" });
  assert.equal(at(rows, 1, 0).play, null, "a friend's source has no button");
});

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
  nextKey: null,
  marked: 0,
  slotsLeft: now[0]?.slots ?? 0,
  phase: "playing",
  turnTimeMs: null,
  timeLeftMs: null,
  ...over,
});
const key = (member, source = Q) => ({ member, source });
const rrView = (turns, over = {}) => view({ mode: { kind: "roundRobin", turnMs: 30000 }, turns, ...over });

test("Round robin with turns: a row shows the turn number, and a member with two blocks both", () => {
  const t = turnsOf([played(0), played(1), played(2), played(0)], { nextKey: key(1) });
  const rows = readyRows(rrView(t, { stage: { member: 0, source: Q } }));
  assert.deepEqual(at(rows, 0, Q).mark, { kind: "turn", turns: [1, 4] });
  assert.deepEqual(at(rows, 1, 0).mark, { kind: "turn", turns: [2] });
  assert.deepEqual(at(rows, 2, 1).mark, { kind: "turn", turns: [3] }, "every row of a member carries their turns");
  assert.deepEqual(at(rows, 2, 0).mark, at(rows, 2, 1).mark);
});

test("Round robin with turns: a member with a queue and a share has both rows with the same turns", () => {
  const t = turnsOf([played(1), played(2)]);
  const rows = readyRows(rrView(t));
  assert.deepEqual(at(rows, 1, 0).mark, { kind: "turn", turns: [1] });
  assert.deepEqual(at(rows, 1, Q).mark, { kind: "turn", turns: [1] });
});

test("Round robin with turns: the count skips blocks of members who left", () => {
  const t = turnsOf([played(null, 1, ["left"]), played(1), played(null, 2, ["ended", "left"]), played(2)]);
  const rows = readyRows(rrView(t));
  assert.deepEqual(at(rows, 1, 0).mark.turns, [1]);
  assert.deepEqual(at(rows, 2, 0).mark.turns, [2]);
});

test("Round robin with turns: a played block still shows its turn", () => {
  const t = turnsOf([played(0, 1, ["ended"]), played(1)], { at: 1, onStage: 1, nextKey: key(0) });
  const rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.deepEqual(at(rows, 0, Q).mark, { kind: "turn", turns: [1] });
});

test("Round robin with turns: the row on stage says song 2 of 3", () => {
  const t = turnsOf([played(1, 3, ["ended"]), played(2)], { onStage: 1, marked: 1, slotsLeft: 2, nextKey: key(2, 0) });
  const rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 1, 0).state, "stage");
  assert.equal(at(rows, 1, 0).note, "song 2 of 3");
  assert.equal(at(rows, 1, Q).note, null, "the member's other row says nothing");
  assert.equal(at(rows, 1, Q).state, null);
});

test("Round robin with turns: Next is after this song on the last song, else in N songs", () => {
  let t = turnsOf([played(1, 2, ["ended"]), played(2)], { onStage: 1, marked: 1, slotsLeft: 1, nextKey: key(2, 0) });
  let rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 2, 0).state, "next");
  assert.equal(at(rows, 2, 0).note, "after this song");
  t = turnsOf([played(1, 3), played(2)], { onStage: 1, marked: 0, slotsLeft: 3, nextKey: key(2, 0) });
  rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 2, 0).note, "in 3 songs");
  t = turnsOf([played(1, 3, ["ended"]), played(2)], { onStage: 1, marked: 1, slotsLeft: 2, nextKey: key(2, 0) });
  rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 2, 0).note, "in 2 songs");
});

test("Round robin with turns: Next is the stream the host picked, a queue with songs or a share", () => {
  const stage = { member: 2, source: 0 };
  let t = turnsOf([played(2), played(1)], { onStage: 2, nextKey: key(1) });
  let rows = readyRows(rrView(t, { stage }));
  assert.equal(at(rows, 1, Q).state, "next", "Bo has songs queued");
  assert.equal(at(rows, 1, 0).state, "live");
  assert.equal(at(rows, 1, 0).note, null);
  t = turnsOf([played(2), played(1)], { onStage: 2, nextKey: key(1, 0) });
  rows = readyRows(rrView(t, { stage }));
  assert.equal(at(rows, 1, 0).state, "next", "the stream the host picked");
  assert.equal(at(rows, 1, 0).note, "after this song");
  assert.equal(at(rows, 1, Q).state, null, "the queue row is not Next");
  t = turnsOf([played(1), played(2)], { onStage: 1, nextKey: key(2, 0) });
  rows = readyRows(rrView(t, { stage: { member: 1, source: Q } }));
  assert.equal(at(rows, 2, 0).state, "next", "the lowest share of a member with two");
  assert.equal(at(rows, 2, 1).state, "live");
});

test("Round robin with turns: nobody is next when nobody else is ready", () => {
  const t = turnsOf([played(1)], { onStage: 1, nextKey: null });
  const rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.ok(rows.every((r) => r.state !== "next"));
});

test("Round robin with turns: a member with no block is not in the sequence", () => {
  const t = turnsOf([played(1), played(2)], { onStage: 1, nextKey: key(2, 0) });
  const rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 3, Q).tag, "out");
  assert.equal(at(rows, 3, Q).mark, null);
  assert.equal(at(rows, 0, Q).tag, "out");
  assert.equal(at(rows, 1, Q).tag, null, "a member in the sequence is in");
  assert.equal(at(rows, 1, Q).note, null, "a member in the sequence says nothing off stage");
});

test("Round robin with turns: a member added to the saved change plays from the next round", () => {
  const t = turnsOf([played(1), played(2)], { onStage: 1, nextKey: key(2, 0), next: rule([block(1), block(2), block(3)]) });
  const rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 3, Q).tag, "nextRound");
  assert.equal(at(rows, 0, Q).tag, "out", "a member in neither round is out");
});

test("Round robin with turns: a preset follows the room, so a member who joined a full round plays from the next", () => {
  const t = turnsOf([played(1), played(2)], { onStage: 1, nextKey: key(2, 0), rule: rule([block(1), block(2)], { follows: "inTurn" }) });
  const rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 3, Q).tag, "nextRound");
});

test("Round robin with turns: a member's first share plays after their queue, and an away member says so", () => {
  const t = turnsOf([played(2), played(1), played(3)], { onStage: 2, nextKey: key(1) });
  const v = rrView(t, { stage: { member: 2, source: 0 }, queue: [{ id: 11, owner: 1 }, { id: 12, owner: 3 }] });
  let rows = readyRows(v);
  assert.equal(at(rows, 1, Q).state, "next");
  assert.equal(at(rows, 1, 0).tag, "afterQueue");
  assert.equal(at(rows, 2, 1).tag, null, "a member with no queue: a share plays as it is");
  rows = readyRows(withMembers({ 3: { away: true } })(v));
  assert.equal(at(rows, 3, Q).tag, "away");
  assert.equal(at(rows, 1, Q).tag, null, "Next shows no tag");
});

test("Round robin with turns: a queue row exists, and the stage row can be a queue", () => {
  const t = turnsOf([played(3), played(1)], { onStage: 3, nextKey: key(1) });
  const rows = readyRows(rrView(t, { stage: { member: 3, source: Q } }));
  assert.ok(at(rows, 3, Q), "Round robin with turns plays queues");
  assert.equal(at(rows, 3, Q).state, "stage");
  assert.equal(at(rows, 3, Q).note, "song 1 of 1");
  assert.ok(rows.every((r) => r.play === null));
});

test("Round robin with time slots: the stage row names a slot only past the first, Next counts down the turn", () => {
  const timed = { kind: "time", ms: 30000, cut: false };
  let t = turnsOf([played(1, 2), played(2)], { onStage: 1, nextKey: key(2, 0), slotsLeft: 2, rule: rule([block(1, 2), block(2)], { slot: timed }) });
  let rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }), 83_400);
  assert.equal(at(rows, 1, 0).note, "slot 1 of 2");
  assert.equal(at(rows, 2, 0).note, "in 1:24");
  t = { ...t, phase: "finishing" };
  rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 2, 0).note, "after this song");
  t = turnsOf([played(1), played(2)], { onStage: 1, nextKey: key(2, 0), rule: rule([block(1), block(2)], { slot: timed }) });
  rows = readyRows(rrView(t, { stage: { member: 1, source: 0 } }));
  assert.equal(at(rows, 1, 0).note, null, "a single timed slot has no count");
});

test("Round robin with turns: an idle stage has no note on the rows", () => {
  const t = turnsOf([played(1), played(2)], { onStage: null, phase: "idle", nextKey: null });
  const rows = readyRows(rrView(t));
  assert.equal(at(rows, 1, 0).state, "live");
  assert.equal(at(rows, 1, 0).note, null);
  assert.deepEqual(at(rows, 1, 0).mark, { kind: "turn", turns: [1] });
});

test("no turns, no notes: the other modes and a 0.4.0 host's round robin carry none", () => {
  for (const r of [readyRows(view()), readyRows(view({ mode: { kind: "queue" } })), readyRows(view({ mode: { kind: "roundRobin", turnMs: 30000 }, turns: null }))]) {
    assert.ok(r.every((x) => x.note === null));
  }
});

test("a row with no song says whose computer it shows, and that no song shows", () => {
  assert.deepEqual(noSong("system", "Everything", true), { title: "Everything on your computer", sub: "No song shown" });
  assert.deepEqual(noSong("system", "Everything", false), { title: "Everything on their computer", sub: "No song shown" });
  assert.deepEqual(noSong("apps", "mpv", false), { title: "mpv", sub: "No song shown" });
});

test("a Multi seat says how many there are", () => {
  assert.equal(seatWords(2), "Seat 2 of 4");
});

test("a queue on stage that its owner has not published is starting, until the source shows", () => {
  const onStage = view({ stage: { member: 3, source: Q } });
  assert.equal(startingOwner(onStage), 3);
  assert.deepEqual(readyRows(onStage).filter((r) => r.starting).map((r) => `${r.member}:${r.source}`), ["3:255"]);
  const started = withMembers({ 3: { sources: [{ id: Q, label: "Queue" }] } })(onStage);
  assert.equal(startingOwner(started), null, "published: playing");
  assert.ok(readyRows(started).every((r) => !r.starting));
  assert.equal(startingOwner(view({ stage: { member: 1, source: 0 } })), null, "a share is never starting");
  assert.equal(startingOwner(view()), null, "nothing on stage");
});

test("an owner who is away, and Multi's seats, are not starting", () => {
  assert.equal(startingOwner(withMembers({ 3: { away: true } })(view({ stage: { member: 3, source: Q } }))), null);
  assert.equal(startingOwner(view({ mode: { kind: "multi" }, stage: { member: 3, source: Q } })), null);
});

test("Queue mode: shares that do not hold the stage wait, and the queue's rows and a share on stage play", () => {
  const v = view({ mode: { kind: "queue" }, stage: { member: 2, source: 1 } });
  const { active, waiting, title } = splitWaiting(readyRows(v), "queue", v.queue.length);
  assert.deepEqual(ids(waiting), ["1:0", "2:0"]);
  assert.deepEqual(ids(active), ["0:255", "1:255", "2:1", "3:255"]);
  assert.equal(title, "Shares wait while the queue plays");
  assert.equal(splitWaiting(readyRows(v), "queue", 0).title, "Shares wait in Queue mode");
});

test("Queue mode: on the last song, the share that plays next keeps its row, and the others wait", () => {
  const v = view({ mode: { kind: "queue" }, stage: { member: 3, source: Q }, queue: [{ id: 10, owner: 3 }], queueNext: { member: 2, source: 1 } });
  const { active, waiting } = splitWaiting(readyRows(v), "queue", v.queue.length);
  assert.ok(ids(active).includes("2:1"));
  assert.deepEqual(ids(waiting), ["1:0", "2:0"]);
});

test("no other mode sets a row aside", () => {
  for (const kind of ["open", "elected", "roundRobin", "multi"]) {
    const rows = readyRows(view({ mode: { kind }, seats: [] }));
    assert.deepEqual(splitWaiting(rows, kind, 4), { active: rows, waiting: [], title: "" }, kind);
  }
});

const votes = (to) => (v) => ({ ...v, members: v.members.map((m) => ({ ...m, vote: to[m.idx] ?? null })) });

test("the Elected win names whose source holds the stage", () => {
  const elected = withMembers({ 0: { sources: [{ id: 0, label: "Spotify" }] } })(view({ mode: { kind: "elected" } }));
  const won = (k) => wonWords(votes({ 1: k })(elected), k);
  assert.equal(won({ member: 2, source: 1 }), "Cy's mpv has the most votes and is on stage.");
  assert.equal(won({ member: 3, source: Q }), "Di's queue has the most votes and is on stage.");
  assert.equal(won({ member: 0, source: 0 }), "Your Spotify has the most votes and is on stage.");
  assert.equal(won({ member: 0, source: Q }), "Your queue has the most votes and is on stage.");
});

test("a stream that holds the stage with no vote for it has not won it", () => {
  const mpv = { member: 2, source: 1 };
  const elected = view({ mode: { kind: "elected" }, stage: mpv });
  assert.equal(wonWords(elected, mpv), "", "nobody voted: the seat that stays when the room leaves Multi, or a stage given back");
  assert.equal(wonWords(votes({ 0: { member: 1, source: 0 } })(elected), mpv), "", "the only vote is for another stream");
  // Di went away: a vote for the queue stays, and counts for nothing.
  const away = withMembers({ 3: { away: true } })(votes({ 0: { member: 3, source: Q } })(view({ mode: { kind: "elected" } })));
  assert.equal(wonWords(away, { member: 3, source: Q }), "");
  assert.equal(wonWords(votes({ 0: mpv })(view({ stage: mpv })), mpv), "", "Open mode elects nobody");
});

test("a stream takes the one stage when it was not the first seat before", () => {
  const spotify = { member: 1, source: 0 };
  const mpv = { member: 2, source: 1 };
  const open = view({ stage: mpv });
  assert.equal(tookStage(undefined, open), null, "the first view of a room: nothing moved");
  assert.equal(tookStage(mpv, open), null, "the same stream holds the stage");
  assert.deepEqual(tookStage(spotify, open), mpv);
  assert.deepEqual(tookStage(null, open), mpv, "an empty stage was taken");
  assert.equal(tookStage(spotify, view()), null, "the stage emptied");
});

test("the seat that stays when the room leaves Multi takes nothing", () => {
  const first = { member: 1, source: 0 };
  const other = { member: 2, source: 1 };
  const multi = view({ mode: { kind: "multi" }, stage: first, seats: [{ key: first }, { key: other }] });
  assert.equal(tookStage(null, multi), null, "a seat taken in Multi is no win");
  assert.equal(tookStage(other, multi), null, "nor is a seat that moves up to first");
  for (const kind of ["open", "elected", "queue", "roundRobin"]) {
    assert.equal(tookStage(multi.stage, view({ mode: { kind }, stage: first })), null, kind);
  }
  assert.deepEqual(tookStage(multi.stage, view({ mode: { kind: "elected" }, stage: other })), other, "the votes moved the stage as the room left Multi");
});
