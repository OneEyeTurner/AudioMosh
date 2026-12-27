// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { inRoomLine, settleFriendCards } from "./friendInvites.ts";

const invite = (id, expiresMs) => ({ from: { key: id, name: id, handle: id, picture: null }, count: 2, cap: 16, expiresMs });

test("a friend in another room shows whose it is, with the name isolated", () => {
  assert.equal(inRoomLine("Miro"), "In \u2068Miro\u2069's room");
});

const keys = (cards) => cards.map((i) => i.from.key);

test("an invite is gone from the moment it expires, and the next look is at the next expiry", () => {
  const list = [invite("past", 99), invite("now", 100), invite("later", 170), invite("soon", 101)];
  const { cards, waitMs } = settleFriendCards(list, [], 100);
  assert.deepEqual(keys(cards), ["later", "soon"]);
  assert.equal(waitMs, 1);
  assert.deepEqual(settleFriendCards([invite("past", 99)], [], 100), { cards: [], moved: false, waitMs: null });
});

test("the cards move when one expires, comes or changes place, and not when one is renewed", () => {
  const list = [invite("top", 100), invite("lower", 200)];
  const shown = settleFriendCards(list, [], 50).cards;
  assert.equal(settleFriendCards(list, shown, 99).moved, false);
  // Rust said nothing: the clock alone took the top card away, and the lower one shifts up.
  assert.equal(settleFriendCards(list, shown, 100).moved, true);
  assert.equal(settleFriendCards([...list, invite("third", 300)], shown, 99).moved, true);
  assert.equal(settleFriendCards([list[1], list[0]], shown, 99).moved, true);
  assert.equal(settleFriendCards([invite("top", 400), list[1]], shown, 99).moved, false);
});
