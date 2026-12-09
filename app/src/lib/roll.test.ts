// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { makeRoll } from "./roll.ts";

test("the same seed and parts give the same number, and any other change gives another", () => {
  const a = makeRoll("room|play 1");
  assert.equal(a("show", 5), makeRoll("room|play 1")("show", 5));
  assert.notEqual(a("show", 5), a("show", 6));
  assert.notEqual(a("show", 5), a("rarity", 5));
  assert.notEqual(a("show", 5), makeRoll("room|play 2")("show", 5));
  assert.notEqual(a("a", "b"), a("ab"), "the parts are told apart");
});

test("numbers stay in [0, 1) and spread evenly, near parts included", () => {
  const r = makeRoll("spread");
  const bins = new Array(10).fill(0);
  const N = 50_000;
  for (let i = 0; i < N; i++) {
    const v = r("n", i);
    assert.ok(v >= 0 && v < 1);
    bins[Math.floor(v * 10)]++;
  }
  for (const b of bins) assert.ok(Math.abs(b / N - 0.1) < 0.01, `bin share ${b / N}`);
});
