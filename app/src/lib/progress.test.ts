// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { heard, heardAt, keyTo, leftMs } from "./progress.ts";

const p = (atMs, paused = false) => ({ member: 1, source: 255, atMs, lengthMs: 200_000, paused });

test("a playing song runs on from when its progress arrived, and stops at its end", () => {
  const h = heard(p(60_000), 1000);
  assert.equal(heardAt(h, 1000), 60_000);
  assert.equal(heardAt(h, 3500), 62_500);
  assert.equal(heardAt(h, 500_000), 200_000, "never past the end");
  assert.equal(heardAt(h, 0), 60_000, "never before its arrival");
});

test("a paused song holds still", () => {
  assert.equal(heardAt(heard(p(60_000, true), 1000), 9000), 60_000);
});

test("the time left and the whole seconds played add up to the length", () => {
  assert.equal(leftMs(0, 200_000), 200_000);
  assert.equal(leftMs(61_999, 200_000), 139_000, "1:01 played, 2:19 left of 3:20");
  assert.equal(leftMs(200_000, 200_000), 0);
  assert.equal(leftMs(250_000, 200_000), 0);
});

test("arrows move 5 s and Page keys 30 s, within the song", () => {
  assert.equal(keyTo("ArrowRight", 60_000, 200_000), 65_000);
  assert.equal(keyTo("ArrowDown", 60_000, 200_000), 55_000);
  assert.equal(keyTo("PageUp", 60_000, 200_000), 90_000);
  assert.equal(keyTo("PageDown", 10_000, 200_000), 0);
  assert.equal(keyTo("ArrowUp", 198_000, 200_000), 200_000);
  assert.equal(keyTo("Tab", 60_000, 200_000), null);
  assert.equal(keyTo("Home", 60_000, 200_000), null, "the browser moves the range to its start");
});
