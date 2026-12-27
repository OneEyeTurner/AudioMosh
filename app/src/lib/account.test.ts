// Run with `npm test` (node --test). No TypeScript-only syntax; imports use the .ts extension.
import { test } from "node:test";
import assert from "node:assert/strict";
import { friendsLine, initial } from "./account.ts";

test("the friends count reads as a sentence", () => {
  assert.equal(friendsLine(0), "No friends from Discord yet");
  assert.equal(friendsLine(1), "1 friend on Discord");
  assert.equal(friendsLine(37), "37 friends on Discord");
});

test("a missing picture is the name's first letter", () => {
  assert.equal(initial("ada"), "A");
  assert.equal(initial("  bix"), "B");
  assert.equal(initial("\u{1F47D} zed"), "\u{1F47D}");
  assert.equal(initial(""), "?");
});
