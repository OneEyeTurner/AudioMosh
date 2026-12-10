// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { MODES, MODE_GROUPS, MODE_LABEL, MODE_RULE, modeToast } from "./modes.ts";

test("every mode has a name and a rule, and Multi follows Queue", () => {
  assert.deepEqual(MODES, ["open", "elected", "roundRobin", "queue", "multi"]);
  for (const m of MODES) {
    assert.ok(MODE_LABEL[m].length > 0, m);
    assert.ok(MODE_RULE[m].length > 0, m);
  }
  assert.deepEqual(Object.keys(MODE_LABEL).sort(), [...MODES].sort());
  assert.deepEqual(Object.keys(MODE_RULE).sort(), [...MODES].sort());
});

test("the rules read as the design words them", () => {
  assert.equal(MODE_RULE.open, "Anyone puts a share on stage");
  assert.equal(MODE_RULE.elected, "The most votes hold the stage");
  assert.equal(MODE_RULE.roundRobin, "Each member plays in turn");
  assert.equal(MODE_RULE.queue, "Queued songs play in turn, one each");
  assert.equal(MODE_RULE.multi, "Up to four play at once");
});

test("the toast is the mode's name and its rule", () => {
  assert.equal(modeToast("multi"), "Multi: up to four play at once.");
  assert.equal(modeToast("open"), "Open: anyone puts a share on stage.");
  assert.equal(modeToast("elected"), "Elected: the most votes hold the stage.");
  assert.equal(modeToast("roundRobin"), "Round robin: each member plays in turn.");
  assert.equal(modeToast("queue"), "Queue: queued songs play in turn, one each.");
});

test("the chip groups every mode once, Multi alone under Everyone at once", () => {
  assert.deepEqual(MODE_GROUPS.map((g) => g.label), ["One at a time", "Everyone at once"]);
  assert.deepEqual(MODE_GROUPS.flatMap((g) => g.modes), MODES, "the groups keep the header's order");
  assert.deepEqual(MODE_GROUPS[1].modes, ["multi"]);
});
