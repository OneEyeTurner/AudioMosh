// Run with `npm test` (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { EYE_SPOTS, HEADS, heart, spiral, star } from "./lookArt.ts";
import { SHAPES } from "./look.ts";

test("every head and every eye count has a drawing", () => {
  assert.deepEqual(SHAPES.head.map((o) => o.id), Object.keys(HEADS));
  assert.deepEqual(SHAPES.eyes.map((o) => o.id), Object.keys(EYE_SPOTS));
});

test("the eyes fit the picture and do not overlap", () => {
  for (const [name, spots] of Object.entries(EYE_SPOTS)) {
    for (const s of spots) assert.ok(s.x - s.r >= 14 && s.x + s.r <= 86 && s.y - s.r >= 30 && s.y + s.r <= 66, `${name} ${JSON.stringify(s)}`);
    for (let i = 0; i < spots.length; i++) {
      for (let j = i + 1; j < spots.length; j++) {
        const [a, b] = [spots[i], spots[j]];
        assert.ok(Math.hypot(a.x - b.x, a.y - b.y) > a.r + b.r, `${name} eyes ${i} and ${j} overlap`);
      }
    }
  }
  assert.deepEqual(["one", "two", "three", "four", "five"].map((n) => EYE_SPOTS[n].length), [1, 2, 3, 4, 5]);
});

test("a dizzy eye's spiral starts in the middle and stays inside its radius", () => {
  const d = spiral(50, 50, 8);
  assert.match(d, /^M50\.00 50\.00( L-?[0-9.]+ -?[0-9.]+){40}$/);
  for (const [, x, y] of d.matchAll(/(-?[0-9.]+) (-?[0-9.]+)/g)) assert.ok(Math.hypot(x - 50, y - 50) <= 8.01);
});

test("a star has two points for each tip, and stays inside its radius", () => {
  assert.equal(star(50, 50, 10).split(" ").length, 10);
  assert.equal(star(50, 50, 10, 0.35, 4).split(" ").length, 8);
  for (const p of star(50, 50, 10).split(" ")) {
    const [x, y] = p.split(",").map(Number);
    assert.ok(Math.hypot(x - 50, y - 50) <= 10.01);
  }
});

test("a heart is one closed path around its middle", () => {
  const d = heart(50, 50, 20);
  assert.match(d, /^M50 57 C.* Z$/);
  assert.equal(d.match(/C/g).length, 4);
});
