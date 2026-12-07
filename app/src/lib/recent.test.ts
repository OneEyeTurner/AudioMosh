// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { company } from "./recent.ts";

const room = (hostWasMe, others) => ({ room: "00", host: hostWasMe ? "me" : others[0], hostWasMe, others, atMs: 0 });

test("the company leaves out the host the title names", () => {
  assert.deepEqual(company(room(false, ["ann", "bob"])), { names: ["bob"], more: 0 });
  assert.deepEqual(company(room(true, ["ann", "bob"])), { names: ["ann", "bob"], more: 0 });
  assert.deepEqual(company(room(false, ["ann"])), { names: [], more: 0 });
});

test("a big room names three and counts the rest", () => {
  const r = room(false, ["h", "a", "b", "c", "d", "e"]);
  assert.deepEqual(company(r), { names: ["a", "b", "c"], more: 2 });
});
