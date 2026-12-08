// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BASS, NONE, PRESETS, REVERB, SPEED, effectsLabel, effectsWords, isNone, playMs, presetOf, respeed, trackPos, valid } from "./effects.ts";

test("each preset is within the room's limits and names itself", () => {
  for (const p of PRESETS) {
    assert.equal(valid(p.effects), true, p.name);
    assert.equal(presetOf(p.effects), p.name);
    assert.equal(effectsLabel(p.effects), p.name);
  }
  assert.deepEqual(PRESETS.find((p) => p.name === "Nightcore")?.effects, { speed: 125, bassDb: 0, reverb: 0 });
});

test("the limits match the room's", () => {
  assert.equal(valid({ speed: SPEED.min, bassDb: BASS.max, reverb: REVERB.max }), true);
  assert.equal(valid({ speed: SPEED.min - 1, bassDb: 0, reverb: 0 }), false);
  assert.equal(valid({ speed: SPEED.max + 1, bassDb: 0, reverb: 0 }), false);
  assert.equal(valid({ speed: 100, bassDb: BASS.max + 1, reverb: 0 }), false);
  assert.equal(valid({ speed: 100, bassDb: 0, reverb: REVERB.max + 1 }), false);
  assert.equal(valid({ speed: 100.5, bassDb: 0, reverb: 0 }), false, "whole numbers only");
});

test("the chip says what is on, and nothing when none is", () => {
  assert.equal(isNone(NONE), true);
  assert.equal(effectsLabel(NONE), "");
  assert.equal(effectsWords(NONE), "");
  assert.equal(effectsLabel({ speed: 90, bassDb: 6, reverb: 20 }), "90% · +6 dB bass · reverb 20%");
  assert.equal(effectsLabel({ speed: 100, bassDb: 0, reverb: 35 }), "reverb 35%");
  assert.equal(effectsWords({ speed: 125, bassDb: 0, reverb: 0 }), "Nightcore: at 125% speed");
});

test("a track plays for its length over its speed", () => {
  assert.equal(playMs(40_000, NONE), 40_000);
  assert.equal(playMs(40_000, { speed: 125, bassDb: 0, reverb: 0 }), 32_000);
  assert.equal(playMs(40_000, { speed: 80, bassDb: 0, reverb: 0 }), 50_000);
});

test("the clock follows a speed change from when it happens", () => {
  let m = { since: 1000, at: 0, speed: 100 };
  assert.equal(trackPos(m, 3000), 2000);
  m = respeed(m, 150, 3000);
  assert.deepEqual(m, { since: 3000, at: 2000, speed: 150 });
  assert.equal(trackPos(m, 5000), 5000, "2 s more at 1.5 times is 3 s of track");
  assert.equal(respeed(m, 150, 9000), m, "the same speed keeps the mark");
  assert.equal(trackPos(m, 2000), 2000, "never before its mark");
});
