import { test } from "node:test";
import assert from "node:assert/strict";
import { readyRows } from "./ready.ts";

const Q = 255;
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

test("Round robin: a turn for each member with a live share, Next after the stage, wrapping", () => {
  const rr = { kind: "roundRobin", turnMs: 30000 };
  let rows = readyRows(view({ mode: rr, stage: { member: 1, source: 0 } }));
  assert.deepEqual(ids(rows), ["1:0", "2:0", "2:1"], "Round robin plays no queue");
  assert.deepEqual(rows.map((r) => r.mark), [{ kind: "turn", n: 1 }, { kind: "turn", n: 2 }, null], "the lowest share takes a member's turn");
  assert.deepEqual(rows.map((r) => r.state), ["stage", "next", "live"]);
  assert.ok(rows.every((r) => r.play === null), "no buttons in Round robin");
  rows = readyRows(view({ mode: rr, stage: { member: 2, source: 0 } }));
  assert.deepEqual(rows.map((r) => r.state), ["next", "stage", "live"], "after the last member the turn wraps to the first");
});

test("Round robin leaves an away member out of the turns, as the host does", () => {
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
