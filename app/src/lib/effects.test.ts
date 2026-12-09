// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BASS, NONE, PITCH, PRESETS, REVERB, SPEED, effectsLabel, effectsTip, effectsWords, isNone, pitchOfSpeed, playMs, presetOf, semis, valid } from "./effects.ts";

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

test("a 1:48 track shows the time it takes at 85, 100 and 105 %", () => {
  const at = (speed: number) => ({ speed, pitch: null, bassDb: 0, reverb: 0 });
  assert.equal(playMs(108_000, at(85)), 127_058, "2:07");
  assert.equal(playMs(108_000, at(100)), 108_000, "1:48");
  assert.equal(playMs(108_000, at(105)), 102_857, "1:43, nearly");
});

test("the effects tip names the preset and lists each effect that is on", () => {
  const slowed = PRESETS.find((p) => p.name === "Slowed + reverb")!.effects;
  assert.deepEqual(effectsTip(slowed, false), {
    preset: "Slowed + reverb",
    rows: [
      { name: "Speed", value: "85%" },
      { name: "Pitch", value: "\u22122.8 st", note: "moves with speed" },
      { name: "Reverb", value: "40%" },
    ],
  });
  assert.deepEqual(effectsTip({ speed: 125, pitch: 0, bassDb: 6, reverb: 0 }, true), {
    preset: null,
    rows: [
      { name: "Speed", value: "125%" },
      { name: "Pitch", value: "kept", note: "apart from speed" },
      { name: "Bass boost", value: "+6 dB" },
      { name: "Loop", value: "on" },
    ],
  });
  assert.deepEqual(effectsTip({ speed: 100, pitch: -3, bassDb: 0, reverb: 0 }, false).rows, [{ name: "Pitch", value: "\u22123 st" }]);
  assert.deepEqual(effectsTip(NONE, false), { preset: null, rows: [] });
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
