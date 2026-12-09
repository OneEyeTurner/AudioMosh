// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BARS, CALM, FLOOR, barHeights, wantLevels } from "./levels.ts";

test("nothing playing keeps the idle look", () => {
  assert.equal(barHeights(false, false, [255, 255, 255, 255, 255, 255, 255]), null);
  assert.equal(barHeights(false, true, null), null);
});

test("the bars follow the levels, bass first, and never drop below the floor", () => {
  const h = barHeights(true, false, [255, 128, 0, 0, 0, 0, 51]);
  assert.deepEqual(h, [1, 128 / 255, FLOOR, FLOOR, FLOOR, FLOOR, 0.2]);
});

test("before the first frame the playing bars rest on the floor", () => {
  assert.deepEqual(barHeights(true, false, null), Array(BARS).fill(FLOOR));
});

test("a short or odd frame cannot break a bar", () => {
  const h = barHeights(true, false, [300, NaN, -5]);
  assert.deepEqual(h, [1, FLOOR, FLOOR, FLOOR, FLOOR, FLOOR, FLOOR]);
});

test("reduced motion shows a calm level that ignores the levels", () => {
  assert.deepEqual(barHeights(true, true, [255, 0, 255, 0, 255, 0, 255]), Array(BARS).fill(CALM));
});

test("the page asks for levels only while the bars move and show", () => {
  assert.equal(wantLevels(true, false, true, false, false), true);
  assert.equal(wantLevels(false, false, true, false, false), false, "nothing plays");
  assert.equal(wantLevels(true, true, true, false, false), false, "reduced motion");
  assert.equal(wantLevels(true, false, false, false, false), false, "window hidden");
  assert.equal(wantLevels(true, false, true, true, false), false, "Settings covers the room");
  assert.equal(wantLevels(true, false, true, true, true), true, "Settings shows the mark picker");
  assert.equal(wantLevels(false, false, true, true, true), false, "the picker with nothing playing");
  assert.equal(wantLevels(true, true, true, true, true), false, "the picker with reduced motion");
  assert.equal(wantLevels(true, false, false, true, true), false, "the picker in a hidden window");
});
