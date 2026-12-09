// Run with `npm test` (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { MAX_SAVED_NAME, cleanName, defaultName, emptyLabel, isWorn, keep, keepLabel, moreLabel, remove, rename, sameBytes, wearLabel } from "./savedLooks.ts";
import { DEFAULT_SETTINGS } from "./settings.ts";

const A = DEFAULT_SETTINGS.look;
const B = A.map((b, i) => (i === 0 ? 7 : b));
const EMPTY = DEFAULT_SETTINGS.savedLooks;

test("a name is trimmed, at most 24 characters, and readable", () => {
  assert.equal(cleanName("  Party night "), "Party night");
  assert.equal(cleanName("x".repeat(40)), "x".repeat(MAX_SAVED_NAME));
  assert.equal(cleanName("\u{1f3b5}".repeat(30)), "\u{1f3b5}".repeat(24), "24 emoji are 24 characters");
  assert.equal(cleanName("   "), null);
  assert.equal(cleanName(""), null);
  assert.equal(cleanName("a\nb"), null, "a control character");
  assert.equal(cleanName("a‮b"), null, "a text direction override");
  assert.equal(cleanName("​ ​"), null, "nothing visible");
  assert.equal(cleanName("<b>Hi</b>"), "<b>Hi</b>", "markup is only text");
});

test("keeping a look fills a place and leaves the others alone", () => {
  const one = keep(EMPTY, 1, A);
  assert.deepEqual(one, [null, { name: "Look 2", look: A }, null]);
  assert.deepEqual(EMPTY, [null, null, null], "the old slots are untouched");
  assert.notEqual(one[1].look, A, "the bytes are copied");
  // Saving over a place keeps its name.
  const named = rename(one, 1, "Party night");
  assert.deepEqual(keep(named, 1, B), [null, { name: "Party night", look: B }, null]);
  assert.equal(defaultName(2), "Look 3");
});

test("renaming needs a good name and a kept look", () => {
  const slots = keep(EMPTY, 0, A);
  assert.equal(rename(slots, 0, "  Everyday ")[0].name, "Everyday");
  assert.equal(rename(slots, 0, "   "), null);
  assert.equal(rename(slots, 2, "Nope"), null, "nothing is kept there");
  assert.equal(rename(slots, 5, "Nope"), null);
});

test("deleting empties a place, and a place that is not one changes nothing", () => {
  const slots = keep(keep(EMPTY, 0, A), 2, B);
  assert.deepEqual(remove(slots, 0), [null, null, { name: "Look 3", look: B }]);
  assert.equal(remove(slots, 3), slots);
  assert.equal(remove(slots, -1), slots);
});

test("a place holds the look being worn when its bytes are the same", () => {
  const slots = keep(EMPTY, 0, A);
  assert.ok(isWorn(slots[0], A));
  assert.ok(!isWorn(slots[0], B));
  assert.ok(!isWorn(null, A));
  assert.ok(sameBytes([1, 2], [1, 2]) && !sameBytes([1, 2], [1, 2, 3]) && !sameBytes([1, 2], [1, 3]));
});

test("each button says what it does", () => {
  const slot = { name: "Party night", look: A };
  assert.equal(wearLabel(1, slot, false), "Wear saved look 2, Party night");
  assert.equal(wearLabel(1, slot, true), "Wear saved look 2, Party night, wearing now");
  assert.equal(keepLabel(2), "Save the look you're wearing as saved look 3");
  assert.equal(emptyLabel(2), "Saved look 3 is empty");
  assert.equal(moreLabel(1), "More for saved look 2");
});
