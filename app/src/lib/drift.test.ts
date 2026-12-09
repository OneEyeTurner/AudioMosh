// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { UPDATES_PER_SECOND, bassOf, breathe, drift, glowColor } from "./drift.ts";

test("time 0 is one fixed frame, the still one reduced motion shows", () => {
  assert.deepEqual(drift(0), drift(0));
  assert.equal(drift(0).length, 4);
});

test("the fields keep to the window while they drift", () => {
  const anchors = [[0.18, 0.2], [0.84, 0.24], [0.22, 0.86], [0.8, 0.82]];
  for (let t = 0; t < 3600; t += 7) {
    drift(t).forEach((d, i) => {
      const [x, y] = [anchors[i][0] + d.dx, anchors[i][1] + d.dy];
      assert.ok(x > 0 && x < 1 && y > 0 && y < 1, `field ${i} at ${t} s: ${x.toFixed(2)}, ${y.toFixed(2)}`);
      assert.ok(d.scale > 0.8 && d.scale < 1.2, `field ${i} size at ${t} s`);
    });
  }
});

test("the fields move slowly: no field crosses a tenth of the window in a second", () => {
  const step = 1 / UPDATES_PER_SECOND;
  for (let t = 0; t < 600; t += 3.3) {
    const [a, b] = [drift(t), drift(t + step)];
    a.forEach((d, i) => assert.ok(Math.hypot(b[i].dx - d.dx, b[i].dy - d.dy) * UPDATES_PER_SECOND < 0.1, `field ${i} at ${t} s`));
  }
});

test("each field's own swing repeats on its period, and the four periods differ", () => {
  // Field 0 swings in x with a period of 61 s.
  for (const t of [0, 10, 33.3]) assert.ok(Math.abs(drift(t)[0].dx - drift(t + 61)[0].dx) < 1e-9);
  assert.notEqual(drift(10)[0].dx, drift(10 + 47)[0].dx);
  assert.notDeepEqual(drift(5), drift(5 + 61));
});

test("the glow follows the two lowest bands, and rests under a soft bass", () => {
  assert.equal(bassOf([0, 0, 0, 0, 0, 0, 0]), 0);
  assert.equal(bassOf([0.25, 0.25, 1, 1, 1, 1, 1]), 0);
  assert.equal(bassOf([1, 1, 0, 0, 0, 0, 0]), 1);
  assert.ok(Math.abs(bassOf([0.55, 0.55, 0, 0, 0, 0, 0]) - 0.5) < 1e-9);
  assert.equal(bassOf([]), 0);
});

test("the glow eases toward the bass, rising faster than it falls", () => {
  const step = 1 / UPDATES_PER_SECOND;
  assert.equal(breathe(0.4, 1, 0), 0.4);
  assert.ok(Math.abs(breathe(0, 1, 60) - 1) < 1e-9);
  const up = breathe(0, 1, step);
  const down = 1 - breathe(1, 0, step);
  assert.ok(up > 0 && up < 1 && down > 0 && down < up, `up ${up}, down ${down}`);
  // One update never covers the whole way, so a kick shows as a swell and not a jump.
  assert.ok(up < 0.6, `one update rises ${up}`);
  // It never passes its target, whichever way it goes.
  let s = 0;
  for (let i = 0; i < 40; i++) {
    const target = i % 8 < 3 ? 1 : 0;
    const next = breathe(s, target, step);
    assert.ok(next >= Math.min(s, target) - 1e-12 && next <= Math.max(s, target) + 1e-12);
    s = next;
  }
});

test("the glow takes the field that stands out most from the ground: the lightest when dark, the darkest when light", () => {
  const field = (color) => ({ color, x: 0.5, y: 0.5, size: 1, alpha: 1 });
  const fields = [field([20, 10, 30]), field([60, 50, 20]), field([5, 5, 5]), field([30, 40, 30])];
  assert.deepEqual(glowColor({ theme: "dark", base: [10, 10, 10], fields }), [60, 50, 20]);
  assert.deepEqual(glowColor({ theme: "light", base: [240, 240, 240], fields }), [5, 5, 5]);
});
