// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { radioPicks, radioTarget } from "./radio.ts";

test("the arrows move through a radio group and wrap", () => {
  assert.equal(radioTarget("ArrowDown", 0, 7), 1);
  assert.equal(radioTarget("ArrowRight", 6, 7), 0);
  assert.equal(radioTarget("ArrowUp", 0, 7), 6);
  assert.equal(radioTarget("ArrowLeft", 3, 7), 2);
  assert.equal(radioTarget("Home", 4, 7), 0);
  assert.equal(radioTarget("End", 1, 7), 6);
});

test("other keys, and an empty group, are not the group's", () => {
  assert.equal(radioTarget("a", 0, 7), null);
  assert.equal(radioTarget("Tab", 0, 7), null);
  assert.equal(radioTarget("ArrowDown", 0, 0), null);
  assert.ok(radioPicks(" ") && radioPicks("Enter"));
  assert.ok(!radioPicks("ArrowDown"));
});
