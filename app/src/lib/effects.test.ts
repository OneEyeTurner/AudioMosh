// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BASS, NONE, PITCH, PRESETS, REVERB, SPEED, effectsLabel, effectsWords, isNone, pitchOfSpeed, playMs, presetOf, respeed, semis, trackPos, valid } from "./effects.ts";

test("each preset is within the room's limits and names itself", () => {
  for (const p of PRESETS) {
    assert.equal(valid(p.effects), true, p.name);
    assert.equal(presetOf(p.effects), p.name);
    assert.equal(effectsLabel(p.effects), p.name);
  }
  assert.deepEqual(PRESETS.find((p) => p.name === "Nightcore")?.effects, { speed: 125, pitch: null, bassDb: 0, reverb: 0 });
});

test("the limits match the room's", () => {
  assert.equal(valid({ speed: SPEED.min, pitch: null, bassDb: BASS.max, reverb: REVERB.max }), true);
  assert.equal(valid({ speed: SPEED.min - 1, pitch: null, bassDb: 0, reverb: 0 }), false);
  assert.equal(valid({ speed: SPEED.max + 1, pitch: null, bassDb: 0, reverb: 0 }), false);
  assert.equal(valid({ speed: 100, pitch: null, bassDb: BASS.max + 1, reverb: 0 }), false);
  assert.equal(valid({ speed: 100, pitch: null, bassDb: 0, reverb: REVERB.max + 1 }), false);
  assert.equal(valid({ speed: 100.5, pitch: null, bassDb: 0, reverb: 0 }), false, "whole numbers only");
  assert.equal(valid({ speed: 100, pitch: PITCH.min, bassDb: 0, reverb: 0 }), true);
  assert.equal(valid({ speed: 100, pitch: PITCH.max, bassDb: 0, reverb: 0 }), true);
  assert.equal(valid({ speed: 100, pitch: PITCH.max + 1, bassDb: 0, reverb: 0 }), false);
  assert.equal(valid({ speed: 100, pitch: PITCH.min - 1, bassDb: 0, reverb: 0 }), false);
  assert.equal(valid({ speed: 100, pitch: 1.5, bassDb: 0, reverb: 0 }), false, "whole semitones");
});

test("the chip says what is on, and nothing when none is", () => {
  assert.equal(isNone(NONE), true);
  assert.equal(effectsLabel(NONE), "");
  assert.equal(effectsWords(NONE), "");
  assert.equal(effectsLabel({ speed: 90, pitch: null, bassDb: 6, reverb: 20 }), "90% · +6 dB bass · reverb 20%");
  assert.equal(effectsLabel({ speed: 100, pitch: null, bassDb: 0, reverb: 35 }), "reverb 35%");
  assert.equal(effectsWords({ speed: 125, pitch: null, bassDb: 0, reverb: 0 }), "Nightcore: at 125% speed");
});

test("a track plays for its length over its speed", () => {
  assert.equal(playMs(40_000, NONE), 40_000);
  assert.equal(playMs(40_000, { speed: 125, pitch: null, bassDb: 0, reverb: 0 }), 32_000);
  assert.equal(playMs(40_000, { speed: 80, pitch: null, bassDb: 0, reverb: 0 }), 50_000);
});

test("a 1:48 track shows the time it takes at 85, 100 and 105 %, and a speed change mid-song keeps its place", () => {
  const at = (speed: number) => ({ speed, pitch: null, bassDb: 0, reverb: 0 });
  assert.equal(playMs(108_000, at(85)), 127_058, "2:07");
  assert.equal(playMs(108_000, at(100)), 108_000, "1:48");
  assert.equal(playMs(108_000, at(105)), 102_857, "1:43, nearly");
  // A minute in at 100 %, the room moves to 85 %: the place in the track holds, so the bar does
  // not move, and the rest takes longer, 48 s becoming 56.5 s.
  let m = { since: 0, at: 0, speed: 100 };
  m = respeed(m, 85, 60_000);
  assert.equal(trackPos(m, 60_000), 60_000);
  assert.equal(playMs(108_000 - trackPos(m, 60_000), at(85)), 56_470);
  // Ten more seconds of the room's time play 8.5 s of the track.
  assert.equal(trackPos(m, 70_000), 68_500);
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

test("a pitch apart from the speed shows on the chip and in words", () => {
  assert.equal(effectsLabel({ speed: 100, pitch: 3, bassDb: 0, reverb: 0 }), "pitch +3");
  assert.equal(effectsLabel({ speed: 125, pitch: 0, bassDb: 0, reverb: 0 }), "125% · same pitch");
  assert.equal(effectsLabel({ speed: 90, pitch: -2, bassDb: 6, reverb: 0 }), "90% · pitch \u22122 · +6 dB bass");
  assert.equal(effectsLabel({ speed: 100, pitch: 0, bassDb: 0, reverb: 0 }), "", "the track as it is");
  assert.equal(presetOf({ speed: 125, pitch: 0, bassDb: 0, reverb: 0 }), null, "Nightcore moves the pitch");
  assert.equal(effectsWords({ speed: 100, pitch: -1, bassDb: 0, reverb: 0 }), "pitch down 1 semitone");
  assert.equal(effectsWords({ speed: 125, pitch: 0, bassDb: 0, reverb: 0 }), "at 125% speed, at the same pitch");
  assert.equal(effectsWords({ speed: 100, pitch: 12, bassDb: 0, reverb: 0 }), "pitch up 12 semitones");
});

test("a pitch that moves with the speed moves as a record does", () => {
  assert.equal(pitchOfSpeed(100), 0);
  assert.equal(pitchOfSpeed(200), 12);
  assert.equal(pitchOfSpeed(50), -12);
  assert.equal(semis(pitchOfSpeed(125), 1), "+3.9");
  assert.equal(semis(pitchOfSpeed(85), 1), "\u22122.8");
  assert.equal(semis(0.04, 1), "0");
});
