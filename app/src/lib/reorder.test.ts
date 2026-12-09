// Node strips the types, so this file uses only TypeScript syntax Node can erase (no enum, runtime
// namespace, parameter property or import alias) and imports with the .ts extension.
import { test } from "node:test";
import assert from "node:assert/strict";
import { MOVE_SINCE, moved, pinned, targets } from "./reorder.ts";

// The Rust fixture: entries 0 to 4 for members 1, 2, 1, 2, 1, so the rounds run 1 2 1 2 1.
const rounds = [0, 1, 2, 3, 4].map((id) => ({ id, owner: [1, 2, 1, 2, 1][id] }));
const ids = (q) => q.map((e) => e.id);
const owners = (q) => q.map((e) => e.owner);

test("MoveQueued needs audiomosh/29", () => {
  assert.equal(MOVE_SINCE, 29);
});

test("an owner's move trades places among their own entries and every place keeps its owner", () => {
  const q = moved(rounds, 4, 2);
  assert.deepEqual(ids(q), [0, 1, 4, 3, 2]);
  assert.deepEqual(owners(q), [1, 2, 1, 2, 1]);
  assert.deepEqual(ids(moved(q, 2, 4)), [0, 1, 2, 3, 4], "and back");
  assert.deepEqual(ids(moved(rounds, 1, 3)), [0, 3, 2, 1, 4]);
});

test("a move between two owners is a free move that shifts the ones between", () => {
  const q = moved(rounds, 3, 2);
  assert.deepEqual(ids(q), [0, 1, 3, 2, 4]);
  assert.deepEqual(owners(q), [1, 2, 2, 1, 1], "a free move may break a round");
  assert.deepEqual(ids(moved(q, 2, 4)), [0, 1, 3, 4, 2]);
});

test("moving to its own place, or to an entry the queue lacks, changes nothing", () => {
  assert.deepEqual(ids(moved(rounds, 2, 2)), [0, 1, 2, 3, 4]);
  assert.deepEqual(ids(moved(rounds, 9, 2)), [0, 1, 2, 3, 4]);
  assert.deepEqual(ids(moved(rounds, 2, 9)), [0, 1, 2, 3, 4]);
});

test("a move returns a new array and keeps the entries", () => {
  const q = moved(rounds, 4, 2);
  assert.notEqual(q, rounds);
  assert.deepEqual(ids(rounds), [0, 1, 2, 3, 4]);
  assert.deepEqual(ids(q).sort(), [0, 1, 2, 3, 4]);
});

test("a guest may move their own entries among their own places, never the one that plays", () => {
  // Queue mode: the head plays.
  assert.deepEqual(targets(rounds, 4, 1, 0, [0]), [2, 4]);
  assert.deepEqual(targets(rounds, 2, 1, 0, [0]), [2, 4]);
  assert.deepEqual(targets(rounds, 0, 1, 0, [0]), [], "the head stays");
  assert.deepEqual(targets(rounds, 3, 1, 0, [0]), [], "a friend's entry is not mine");
  assert.deepEqual(targets(rounds, 3, 2, 0, [0]), [1, 3], "member 2 has two places");
});

test("the host may move any entry onto any place behind the one that plays", () => {
  assert.deepEqual(targets(rounds, 3, 0, 0, [0]), [1, 2, 3, 4]);
  assert.deepEqual(targets(rounds, 4, 0, 0, [0]), [1, 2, 3, 4]);
});

test("the host's fold of a friend's songs lists only that friend's entries", () => {
  const theirs = rounds.filter((e) => e.owner === 1);
  assert.deepEqual(targets(theirs, 4, 0, 0, [0]), [2, 4]);
});

test("nothing goes at or before an entry that plays, and an entry before it may go behind it", () => {
  // Open: the first entry of member 1 plays, behind member 2's.
  const open = [{ id: 7, owner: 2 }, { id: 8, owner: 1 }, { id: 9, owner: 1 }, { id: 10, owner: 2 }];
  assert.deepEqual(targets(open, 9, 1, 0, [8]), [9], "my own place behind it is the only one: it is at the head of mine");
  assert.deepEqual(targets(open, 7, 0, 0, [8]), [7, 9, 10], "the host moves 7 behind the playing entry");
  assert.deepEqual(targets(open, 10, 2, 0, [8]), [10], "member 2's other entry is before it");
});

test("an entry that is not in the list, or not mine to move, has no targets", () => {
  assert.deepEqual(targets(rounds, 9, 0, 0, []), []);
  assert.deepEqual(targets(rounds, 1, 1, 0, []), []);
});

test("every target is a move the room takes: ids kept, owners kept for a move between one owner's entries", () => {
  for (const me of [0, 1, 2]) {
    for (const e of rounds) {
      for (const to of targets(rounds, e.id, me, 0, [0])) {
        const q = moved(rounds, e.id, to);
        assert.deepEqual(ids(q).sort(), [0, 1, 2, 3, 4]);
        assert.equal(q[0].id, 0, "the head stays");
        if (rounds[to].owner === e.owner) assert.deepEqual(owners(q), owners(rounds));
      }
    }
  }
});

// The reviewer's room: Queue mode, member 2's live share holds the stage, and the queue is a (1),
// b (2), c (1). The head waits for member 1 to start it, so no seat names it.
const waiting = {
  me: 1,
  mode: { kind: "queue" },
  stage: { member: 2, source: 0 },
  seats: [{ key: { member: 2, source: 0 }, entry: null }],
  members: [],
  queue: [
    { id: 10, owner: 1, title: "a" },
    { id: 11, owner: 2, title: "b" },
    { id: 12, owner: 1, title: "c" },
  ],
};

test("in Queue mode the head is pinned while it waits off stage, as the room's playing_tracks has it", () => {
  assert.deepEqual(pinned(waiting), [10]);
  const list = waiting.queue;
  assert.deepEqual(targets(list, 12, 1, 0, pinned(waiting)), [12], "the owner's c may not take a's place");
  assert.deepEqual(targets(list, 10, 1, 0, pinned(waiting)), [], "nor a move");
  assert.deepEqual(targets(list, 11, 0, 0, pinned(waiting)), [11, 12], "the host's b goes only behind a");
});

test("outside Queue mode the pinned entries are the seats' entries", () => {
  const open = { ...waiting, mode: { kind: "open" }, seats: [{ key: { member: 1, source: 255 }, entry: 10 }] };
  assert.deepEqual(pinned(open), [10]);
  assert.deepEqual(pinned({ ...open, seats: [] }), []);
  assert.deepEqual(pinned({ ...waiting, queue: [] }), []);
});
