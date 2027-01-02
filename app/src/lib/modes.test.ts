// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { MODES, MODE_GROUPS, MODE_LABEL, MODE_RULE, canChangeMode, modeNotice } from "./modes.ts";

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

const at = (kind, over = {}) => ({ me: 2, modeBy: 1, mode: { kind }, members: [{ idx: 1, name: "Bix" }, { idx: 2, name: "Cleo" }], ...over });

test("a notice names who changed the mode, or just the mode when the room does not say", () => {
  assert.equal(modeNotice(at("open"), at("queue")), "\u2068Bix\u2069 changed the mode to Queue.");
  assert.equal(modeNotice(at("open"), at("roundRobin", { modeBy: null })), "The mode is now Round robin.");
  assert.equal(modeNotice(at("open"), at("multi", { modeBy: 7 })), "The mode is now Multi.", "no member holds the index");
});

test("joining a room, an unchanged mode and my own pick say nothing", () => {
  assert.equal(modeNotice(null, at("queue")), null);
  assert.equal(modeNotice(at("queue"), at("queue")), null);
  assert.equal(modeNotice(at("open"), at("queue", { modeBy: 2 })), null);
});

test("the chip groups every mode once, Multi alone under Everyone at once", () => {
  assert.deepEqual(MODE_GROUPS.map((g) => g.label), ["One at a time", "Everyone at once"]);
  assert.deepEqual(MODE_GROUPS.flatMap((g) => g.modes), MODES, "the groups keep the header's order");
  assert.deepEqual(MODE_GROUPS[1].modes, ["multi"]);
});

test("the host always changes the mode, and a member only while it is unlocked", () => {
  assert.equal(canChangeMode({ me: 0, host: 0, modeLocked: true }), true);
  assert.equal(canChangeMode({ me: 2, host: 0, modeLocked: false }), true);
  assert.equal(canChangeMode({ me: 2, host: 0, modeLocked: true }), false);
});
