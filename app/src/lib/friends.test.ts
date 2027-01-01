// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { door, fold, initial, isFull, moreLabel, roomLabel, roomTitle, tone } from "./friends.ts";

const friend = (name) => ({ key: name.toLowerCase(), name, handle: name, picture: null });
const friends = (n) => Array.from({ length: n }, (_, i) => friend(`F${i}`));
const room = (over = {}) => ({ key: "ab12", hostName: "Ada", count: 3, cap: 16, canJoin: true, canAsk: false, friends: [friend("Bix")], ...over });

test("four friends in no room all show, with nothing to fold", () => {
  assert.deepEqual(fold(friends(4), false), { faces: friends(4), hidden: 0, folds: false });
});

test("past four, the rest fold into a count until expanded", () => {
  assert.deepEqual(fold(friends(12), false), { faces: friends(4), hidden: 8, folds: true });
  assert.deepEqual(fold(friends(12), true), { faces: friends(12), hidden: 0, folds: true });
});

test("a room takes its host's name, or a friend's who is in it", () => {
  assert.deepEqual(roomTitle(room()), { before: "", name: "Ada", after: "'s room" });
  assert.equal(roomLabel(room()), "Ada's room, 3 of 16");
  assert.equal(roomLabel(room({ hostName: null })), "A room with Bix, 3 of 16");
});

test("a room is full at its cap", () => {
  assert.equal(isFull(room({ count: 15 })), false);
  assert.equal(isFull(room({ count: 16 })), true);
});

test("a card offers Join where you may walk in, Ask to join where you may ask, and says full before anything", () => {
  assert.equal(door(room()), "join");
  assert.equal(door(room({ canJoin: false, canAsk: true })), "ask");
  assert.equal(door(room({ canJoin: false })), "link");
  assert.equal(door(room({ count: 16, canJoin: false, canAsk: true })), "full");
});

test("the chip says how many friends it hides", () => {
  assert.equal(moreLabel(1), "Show 1 more friend");
  assert.equal(moreLabel(8), "Show 8 more friends");
});

test("a face with no picture shows the first letter, whole, on a color that stays", () => {
  assert.equal(initial(" bix"), "B");
  assert.equal(initial("𝒜da"), "𝒜");
  assert.equal(initial(""), "?");
  assert.equal(tone("ab12", 6), tone("ab12", 6));
  assert.ok(tone("ffffffffffffffff", 6) < 6);
});
