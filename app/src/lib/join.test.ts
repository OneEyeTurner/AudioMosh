// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { joinOffer, multiNotice, ownNote, rowState, seatFreed, seatNumber } from "./join.ts";

const Q = 255;
const seat = (member, source = 0) => ({ key: { member, source } });
// Me (1) with a share, and friends 2, 3, 4, 5 with a share each.
const view = (over = {}) => ({
  me: 1,
  host: 5,
  mode: { kind: "multi" },
  seats: [],
  members: [
    { idx: 1, sources: [{ id: 0, label: "Cider" }] },
    ...[2, 3, 4, 5].map((idx) => ({ idx, sources: [{ id: 0, label: "Tone" }] })),
  ],
  queue: [],
  ...over,
});

test("my own free source offers Join, and a friend's offers nothing", () => {
  const v = view({ seats: [seat(2)] });
  assert.deepEqual(rowState(v, 1, 0), { action: "join", onStage: false, seat: null });
  assert.deepEqual(rowState(v, 3, 0), { action: "none", onStage: false, seat: null });
});

test("my seated source offers Leave, and a friend's seated source only reads On stage", () => {
  const v = view({ seats: [seat(2), seat(1)] });
  assert.deepEqual(rowState(v, 1, 0), { action: "leave", onStage: true, seat: 2 });
  assert.deepEqual(rowState(v, 2, 0), { action: "none", onStage: true, seat: 1 });
});

test("my other source swaps in while one of mine holds a seat", () => {
  const v = view({ seats: [seat(1, Q), seat(2)], queue: [{ id: 3, owner: 1, title: "Night Drive" }] });
  assert.equal(rowState(v, 1, 0).action, "swap");
  assert.equal(rowState(v, 1, Q).action, "leave");
});

test("with four seats taken my free source reads Stage full, and a swap stays possible", () => {
  const full = view({ seats: [seat(2), seat(3), seat(4), seat(5)] });
  assert.equal(rowState(full, 1, 0).action, "full");
  const mine = view({ seats: [seat(2), seat(3), seat(4), seat(1, Q)] });
  assert.equal(rowState(mine, 1, 0).action, "swap", "a seat of mine is not a free seat, but it can change hands");
});

test("outside Multi no row has a join button", () => {
  const v = view({ mode: { kind: "open" }, seats: [seat(2)] });
  assert.equal(rowState(v, 1, 0).action, "none");
  assert.equal(rowState(v, 2, 0).onStage, true);
});

test("a seat's number counts from 1 in seat order", () => {
  const v = view({ seats: [seat(3), seat(2)] });
  assert.equal(seatNumber(v, 2, 0), 2);
  assert.equal(seatNumber(v, 4, 0), null);
});

test("the join offer names my share, else my queue, and needs a free seat", () => {
  assert.deepEqual(joinOffer(view()), { source: 0, label: "Cider" });
  const queueOnly = view({ members: [{ idx: 1, sources: [] }], queue: [{ id: 3, owner: 1, title: "Night Drive" }] });
  assert.deepEqual(joinOffer(queueOnly), { source: Q, label: "your queue" });
  assert.equal(joinOffer(view({ members: [{ idx: 1, sources: [] }] })), null, "nothing to join with");
  assert.equal(joinOffer(view({ seats: [seat(1)] })), null, "I hold a seat");
  assert.equal(joinOffer(view({ seats: [seat(2), seat(3), seat(4), seat(5)] })), null, "the stage is full");
  assert.equal(joinOffer(view({ mode: { kind: "open" } })), null);
});

test("a freed seat is news to members who could join, but not to the one who left", () => {
  const before = view({ seats: [seat(2), seat(3)] });
  const after = view({ seats: [seat(3)] });
  assert.equal(seatFreed(before, after), true);
  assert.equal(seatFreed(before, view({ seats: [seat(2), seat(3)] })), false, "nothing left");
  assert.equal(seatFreed(null, after), false);
  assert.equal(seatFreed(view({ mode: { kind: "open" }, seats: [seat(2)] }), view({ seats: [] })), false, "the mode just changed");
  const mineLeft = [view({ seats: [seat(1), seat(3)] }), view({ seats: [seat(3)] })];
  assert.equal(seatFreed(...mineLeft), false, "I left");
  const noShare = view({ seats: [seat(3)], members: [{ idx: 1, sources: [] }] });
  assert.equal(seatFreed(before, noShare), false, "I have nothing to join with");
});

test("Your audio says the seat, or what the hand-off holds and whether the stage is full", () => {
  const base = { seat: null, taken: 2, held: "nothing", label: "Cider", everything: false };
  assert.equal(ownNote({ ...base, seat: 2 }), "Seat 2 of 4 · not played back to you");
  assert.equal(ownNote({ ...base, held: "paused" }), "Cider paused while others are on stage");
  assert.equal(ownNote({ ...base, held: "muted", taken: 4 }), "Cider muted · Stage full");
  assert.equal(ownNote({ ...base, held: "paused", taken: 4, everything: true }), "Your players paused · Stage full");
  assert.equal(ownNote(base), null, "nothing held, a seat free: the row just says Live");
  assert.equal(ownNote({ ...base, taken: 4 }), "Stage full", "Live · Stage full");
});

test("a mode change tells every member but the host the mode's rule", () => {
  const open = view({ mode: { kind: "open" } });
  assert.deepEqual(multiNotice(open, view({ mode: { kind: "queue" } })), { text: "Queue: queued songs play in turn, one each.", offer: null });
  assert.equal(multiNotice(open, view({ mode: { kind: "queue" }, host: 1 })), null, "the host switched it");
  assert.equal(multiNotice(null, view()), null, "a first view is no change");
  assert.equal(multiNotice(view(), view()), null, "nothing changed");
});

test("switching to Multi offers a seat to a member with something to join with", () => {
  const open = view({ mode: { kind: "open" } });
  assert.deepEqual(multiNotice(open, view()), { text: "Multi: up to four play at once.", offer: { source: 0, label: "Cider" } });
  const nothing = view({ members: [{ idx: 1, sources: [] }] });
  assert.deepEqual(multiNotice(open, nothing), { text: "Multi: up to four play at once.", offer: null });
  const full = view({ seats: [seat(2), seat(3), seat(4), seat(5)] });
  assert.equal(multiNotice(open, full).offer, null, "no free seat");
  const seated = view({ seats: [seat(1)] });
  assert.equal(multiNotice(open, seated).offer, null, "I hold one");
});

test("a freed seat tells those who could join, with the same offer", () => {
  const n = multiNotice(view({ seats: [seat(2), seat(3)] }), view({ seats: [seat(3)] }));
  assert.deepEqual(n, { text: "A seat on stage is free.", offer: { source: 0, label: "Cider" } });
  assert.equal(multiNotice(view({ seats: [seat(1), seat(3)] }), view({ seats: [seat(3)] })), null, "not the member who left");
});
