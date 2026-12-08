// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BARS, CALM, FLOOR, artHue, barHeights, wantLevels } from "./levels.ts";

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
  assert.equal(wantLevels(true, false, true, false), true);
  assert.equal(wantLevels(false, false, true, false), false, "nothing plays");
  assert.equal(wantLevels(true, true, true, false), false, "reduced motion");
  assert.equal(wantLevels(true, false, false, false), false, "window hidden");
  assert.equal(wantLevels(true, false, true, true), false, "Settings covers the room");
});

/** RGBA bytes of `n` pixels of one color. */
const fill = (rgb: number[], n = 16) => Array.from({ length: n }, () => [...rgb, 255]).flat();

test("art lends the hue of its vivid pixels", () => {
  assert.equal(artHue(fill([255, 0, 0])), 0);
  assert.equal(artHue(fill([0, 200, 0])), 120);
  assert.equal(artHue(fill([30, 60, 240])), 231);
  // Mostly gray with a vivid orange patch: the orange wins.
  assert.equal(artHue([...fill([128, 128, 128], 12), ...fill([255, 128, 0], 4)]), 30);
});

test("red on both ends of the hue circle stays red", () => {
  const hue = artHue([...fill([255, 0, 40], 8), ...fill([255, 40, 0], 8)]);
  assert.ok(hue === 0 || hue === 359 || hue === 1, `hue ${hue}`);
});

test("gray, dark or clashing art lends no hue", () => {
  assert.equal(artHue(fill([128, 128, 128])), null);
  assert.equal(artHue(fill([20, 10, 10])), null, "too dark to read as a color");
  assert.equal(artHue([...fill([255, 0, 0], 8), ...fill([0, 255, 255], 8)]), null, "red and cyan cancel");
  assert.equal(artHue([]), null);
});
