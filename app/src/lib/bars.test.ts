// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BAR_STYLES, PEAK_FALL, STILL, capsFalling, holdPeaks, nextStyle, wavePath } from "./bars.ts";
import { BARS, CALM, barHeights } from "./levels.ts";

test("the style button walks through all four styles and comes back", () => {
  assert.deepEqual(BAR_STYLES, ["bars", "mirror", "peaks", "wave"]);
  let s = "bars";
  const seen = [];
  for (let i = 0; i < 4; i++) { seen.push(s); s = nextStyle(s); }
  assert.deepEqual(seen, ["bars", "mirror", "peaks", "wave"]);
  assert.equal(s, "bars");
});

test("a cap jumps up with its bar and falls slowly after it", () => {
  assert.deepEqual(holdPeaks(null, [0.2, 0.9], 33), [0.2, 0.9], "the first frame puts the caps on the bars");
  const up = holdPeaks([0.5, 0.5], [0.8, 0.1], 0);
  assert.deepEqual(up, [0.8, 0.5]);
  const down = holdPeaks(up, [0.1, 0.1], 100);
  assert.ok(Math.abs(down[0] - (0.8 - PEAK_FALL * 0.1)) < 1e-9);
  assert.ok(Math.abs(down[1] - (0.5 - PEAK_FALL * 0.1)) < 1e-9);
  // Given long enough, a cap settles on its bar and no lower.
  assert.deepEqual(holdPeaks([0.9], [0.3], 60000), [0.3]);
});

test("in a silence the caps land on their bars within about 1.1 s, though no frame comes", () => {
  // What levels.rs sends, read as bands from 0 to 1: a second of loud frames every 33 ms, the
  // analyzer falling over 400 ms, one frame of zeros, then nothing for as long as the stage
  // stays silent.
  let t = 0;
  let at = 0;
  let caps = null;
  let bars = null;
  const frame = (bytes) => {
    bars = barHeights(true, false, bytes);
    caps = holdPeaks(caps, bars, t - at);
    at = t;
  };
  for (; t < 1000; t += 33) frame(Array(BARS).fill(1));
  for (let l = 255; l > 0; l -= 21, t += 33) frame(Array(BARS).fill(l / 255));
  frame(Array(BARS).fill(0));
  assert.ok(caps.every((c, i) => c > bars[i] + 0.5), "the frame of zeros leaves the caps in the air");
  // The page's animation frames take over until every cap rests on its bar.
  const silent = t;
  while (capsFalling(caps, bars)) {
    t += 16;
    caps = holdPeaks(caps, bars, t - at);
    at = t;
    assert.ok(t - silent < 3000, "the caps never landed");
  }
  assert.deepEqual(caps, bars);
  assert.ok(t - silent <= 1150, `landed after ${t - silent} ms`);
});

test("caps that rest on their bars, or no caps, need no animation frame", () => {
  assert.equal(capsFalling([0.3, 0.5], [0.3, 0.5]), false);
  assert.equal(capsFalling([0.3, 0.51], [0.3, 0.5]), true);
  assert.equal(capsFalling(null, [0.3]), false);
  assert.equal(capsFalling([0.3], null), false);
  assert.equal(capsFalling([0], [NaN]), false, "a bar that is not a number stands at 0");
});

test("a cap stays between its bar and the top, whatever arrives", () => {
  assert.deepEqual(holdPeaks([5, -3, NaN], [0.2, 2, NaN], 10), [1, 1, 0]);
  assert.deepEqual(holdPeaks([0.4], [0.1], -50), [0.4], "time never runs backward");
});

test("the wave passes through every point and stays inside its box", () => {
  const d = wavePath([0, 1, 0.5], 100, 50);
  assert.match(d, /^M0\.00,50\.00 C/);
  assert.ok(d.includes("50.00,0.00"), "the second point, at the top");
  assert.ok(d.endsWith("100.00,25.00"), "the last point");
  for (const m of d.matchAll(/(-?[\d.]+),(-?[\d.]+)/g)) {
    assert.ok(Number(m[1]) >= 0 && Number(m[1]) <= 100 && Number(m[2]) >= 0 && Number(m[2]) <= 50, m[0]);
  }
  assert.equal(wavePath([], 100, 50), "");
  assert.equal(wavePath([0.5], 100, 50), "M0.00,25.00");
  assert.ok(!wavePath([NaN, 7, -1], 10, 10).includes("NaN"));
});

test("every style has a still frame of seven bars to hold under reduced motion", () => {
  for (const s of BAR_STYLES) {
    assert.equal(STILL[s].heights.length, BARS, s);
    assert.ok(STILL[s].heights.every((h) => h > 0 && h <= 1), s);
    if (STILL[s].peaks) STILL[s].peaks.forEach((p, i) => assert.ok(p >= STILL[s].heights[i], s));
  }
  assert.deepEqual(STILL.bars.heights, Array(BARS).fill(CALM));
  assert.ok(new Set(STILL.wave.heights).size > 1, "a flat wave would read as a line");
  assert.ok(STILL.peaks.peaks, "the peaks style holds its caps");
});
