// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BARS, CALM, FLOOR, barHeights, beatStrength, isBeat, loudness, parseFrame, parseSeats, wantLevels } from "./levels.ts";

const frame = (bands, beats) => ({ bands, beats });
const quiet = Array(BARS).fill(0);
const loud = Array(BARS).fill(0.5);

test("a frame is seven band bytes and a counter, and the bands come out from 0 to 1", () => {
  assert.deepEqual(parseFrame([255, 51, 0, 0, 0, 0, 0, 9]), { bands: [1, 0.2, 0, 0, 0, 0, 0], beats: 9 });
  assert.deepEqual(parseFrame([0, 0, 0, 0, 0, 0, 0, 255]), { bands: quiet, beats: 255 });
});

test("a payload that is not exactly eight finite numbers is no frame", () => {
  const bad = [
    null, undefined, "levels", 7, {}, [], [1, 2, 3],
    [0, 0, 0, 0, 0, 0, 0], // the seven bytes of an engine from before the counter
    [0, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, NaN],
    [0, 0, 0, 0, 0, 0, 0, Infinity],
    [-Infinity, 0, 0, 0, 0, 0, 0, 0],
    ["255", 0, 0, 0, 0, 0, 0, 0],
    [null, 0, 0, 0, 0, 0, 0, 0],
    { length: 8, 0: 1 },
  ];
  for (const p of bad) assert.equal(parseFrame(p), null, JSON.stringify(p));
});

test("a byte outside 0 to 255 is held to it, and the counter stays a whole byte", () => {
  assert.deepEqual(parseFrame([300, -5, 128, 0, 0, 0, 0, 999]), { bands: [1, 0, 128 / 255, 0, 0, 0, 0], beats: 255 });
  assert.equal(parseFrame([0, 0, 0, 0, 0, 0, 0, -3]).beats, 0);
  assert.equal(parseFrame([0, 0, 0, 0, 0, 0, 0, 6.4]).beats, 6);
});

test("a changed counter with sound in the frame is a beat", () => {
  assert.equal(isBeat(frame(loud, 4), frame(loud, 5)), true);
  assert.equal(isBeat(frame(loud, 4), frame(loud, 4)), false, "the same counter is the same beat");
  assert.equal(isBeat(frame(loud, 255), frame(loud, 0)), true, "the counter wraps");
  assert.equal(isBeat(frame(loud, 4), frame(loud, 200)), true, "frames lost on the way lose no beat");
});

test("the first frame after the page asks only sets the baseline", () => {
  assert.equal(isBeat(null, frame(loud, 77)), false);
  assert.equal(isBeat(null, frame(loud, 0)), false);
});

test("a frame of silence is never a beat, even when its counter moved", () => {
  assert.equal(isBeat(frame(loud, 4), frame(quiet, 5)), false);
  assert.equal(isBeat(frame(quiet, 4), frame(quiet, 5)), false);
  assert.equal(isBeat(frame(quiet, 4), frame([0, 0, 0, 0, 0, 0, 1 / 255], 5)), true, "any sound is sound");
});

test("a beat hits as hard as the bass that carried it, never below a third", () => {
  assert.equal(beatStrength(frame([1, 0, 0, 0, 0, 0, 0], 1)), 1);
  assert.equal(beatStrength(frame([0, 1, 1, 1, 1, 1, 1], 1)), 0.35);
  assert.ok(Math.abs(beatStrength(frame([0.5, 0, 0, 0, 0, 0, 0], 1)) - 0.675) < 1e-9);
});

test("loudness is the mean of the bands", () => {
  assert.equal(loudness(quiet), 0);
  assert.equal(loudness(Array(BARS).fill(1)), 1);
  assert.ok(Math.abs(loudness([1, 0, 0, 0, 0, 0, 0]) - 1 / 7) < 1e-9);
  assert.equal(loudness([]), 0);
});

test("nothing playing keeps the idle look", () => {
  assert.equal(barHeights(false, false, Array(BARS).fill(1)), null);
  assert.equal(barHeights(false, true, null), null);
});

test("the bars follow the levels, bass first, and never drop below the floor", () => {
  const h = barHeights(true, false, [1, 128 / 255, 0, 0, 0, 0, 0.2]);
  assert.deepEqual(h, [1, 128 / 255, FLOOR, FLOOR, FLOOR, FLOOR, 0.2]);
});

test("before the first frame the playing bars rest on the floor", () => {
  assert.deepEqual(barHeights(true, false, null), Array(BARS).fill(FLOOR));
});

test("a short or odd frame cannot break a bar", () => {
  const h = barHeights(true, false, [1.2, NaN, -0.5]);
  assert.deepEqual(h, [1, FLOOR, FLOOR, FLOOR, FLOOR, FLOOR, FLOOR]);
});

test("reduced motion shows a calm level that ignores the levels", () => {
  assert.deepEqual(barHeights(true, true, [1, 0, 1, 0, 1, 0, 1]), Array(BARS).fill(CALM));
});

test("the page asks for levels only while the stage moves and shows", () => {
  assert.equal(wantLevels(true, false, true, false, false), true);
  assert.equal(wantLevels(false, false, true, false, false), false, "nothing sounds");
  assert.equal(wantLevels(true, true, true, false, false), false, "reduced motion");
  assert.equal(wantLevels(true, false, false, false, false), false, "window hidden");
  assert.equal(wantLevels(true, false, true, true, false), false, "Settings covers the room");
  assert.equal(wantLevels(true, false, true, true, true), true, "Settings shows the mark picker");
  assert.equal(wantLevels(false, false, true, true, true), false, "the picker with nothing playing");
  assert.equal(wantLevels(true, true, true, true, true), false, "the picker with reduced motion");
  assert.equal(wantLevels(true, false, false, true, true), false, "the picker in a hidden window");
});

test("parseSeats reads each seat's member, source and seven bands from 0 to 1 by its key", () => {
  const seats = parseSeats([
    [1, 0, 255, 51, 0, 0, 0, 0, 0],
    [3, 2, 0, 0, 0, 0, 0, 0, 255],
  ]);
  assert.deepEqual([...seats.keys()], ["1:0", "3:2"]);
  assert.deepEqual(seats.get("1:0"), [1, 0.2, 0, 0, 0, 0, 0]);
  assert.deepEqual(seats.get("3:2"), [0, 0, 0, 0, 0, 0, 1]);
  assert.equal(parseSeats([]).size, 0);
});

test("parseSeats holds bytes to 0 to 255", () => {
  assert.deepEqual(parseSeats([[0, 0, 300, -5, 0, 0, 0, 0, 0]]).get("0:0"), [1, 0, 0, 0, 0, 0, 0]);
});

test("parseSeats refuses what is not a seats frame", () => {
  const ok = [0, 0, 1, 2, 3, 4, 5, 6, 7];
  assert.equal(parseSeats(null), null);
  assert.equal(parseSeats({ length: 1 }), null);
  assert.equal(parseSeats([ok, ok, ok, ok, ok]), null);
  assert.equal(parseSeats([ok.slice(0, 8)]), null);
  assert.equal(parseSeats([[...ok, 9]]), null);
  assert.equal(parseSeats([[0, 0, 1, 2, 3, 4, 5, 6, NaN]]), null);
  assert.equal(parseSeats([[0, 0, 1, 2, 3, 4, 5, 6, "7"]]), null);
  assert.equal(parseSeats([ok, "seat"]), null);
  assert.notEqual(parseSeats([ok, ok, ok, ok]), null);
});
