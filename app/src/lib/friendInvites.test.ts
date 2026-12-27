// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { inRoomLine, liveFriendInvites } from "./friendInvites.ts";

const invite = (id, expiresMs) => ({ from: { key: id, name: id, handle: id, picture: null }, count: 2, cap: 16, expiresMs });

test("a friend in another room shows whose it is, with the name isolated", () => {
  assert.equal(inRoomLine("Miro"), "In \u2068Miro\u2069's room");
});

test("an invite is gone from the moment it expires", () => {
  const list = [invite("past", 99), invite("now", 100), invite("later", 101)];
  assert.deepEqual(liveFriendInvites(list, 100).map((i) => i.from.key), ["later"]);
});
