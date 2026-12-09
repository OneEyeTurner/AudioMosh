// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { throttle } from "./throttle.ts";

// A clock and timers the test moves by hand.
function rig() {
  let t = 0;
  const due = [];
  const sent = [];
  const timers = {
    set: (f, ms) => {
      const h = { f, at: t + ms };
      due.push(h);
      return h;
    },
    clear: (h) => due.splice(due.indexOf(h), 1),
  };
  const advance = (ms) => {
    t += ms;
    for (const h of due.filter((d) => d.at <= t)) {
      due.splice(due.indexOf(h), 1);
      h.f();
    }
  };
  const th = throttle((v) => sent.push([t, v]), 100, () => t, timers);
  return { th, sent, advance, pending: () => due.length };
}

test("the first value goes at once, and a burst after it goes once per 100 ms", () => {
  const { th, sent, advance } = rig();
  th.push(1);
  assert.deepEqual(sent, [[0, 1]]);
  advance(10);
  th.push(2);
  advance(10);
  th.push(3);
  assert.deepEqual(sent, [[0, 1]], "held, not sent");
  advance(80);
  assert.deepEqual(sent, [[0, 1], [100, 3]], "the latest value goes when 100 ms have passed");
  advance(500);
  assert.equal(sent.length, 2, "nothing more is held");
});

test("a value after a quiet spell goes at once", () => {
  const { th, sent, advance } = rig();
  th.push(1);
  advance(250);
  th.push(2);
  assert.deepEqual(sent, [[0, 1], [250, 2]]);
});

test("release sends the final value once and drops what was held", () => {
  const { th, sent, advance, pending } = rig();
  th.push(10);
  advance(20);
  th.push(20);
  advance(20);
  th.release(30);
  assert.deepEqual(sent, [[0, 10], [40, 30]]);
  assert.equal(pending(), 0, "no timer is left to send the held 20");
  advance(500);
  assert.equal(sent.length, 2);
});

test("a release on the value just sent sends nothing more", () => {
  const { th, sent } = rig();
  th.push(1);
  th.release(1);
  assert.equal(sent.length, 1, "the host has it already");
  th.push(2);
  th.release(2);
  assert.deepEqual(sent.map(([, v]) => v), [1, 2]);
});

test("a key press is a push and a release together, and reaches the host once", () => {
  const { th, sent, advance } = rig();
  for (const v of [51, 52, 53]) {
    th.push(v);
    th.release(v);
    advance(5);
  }
  assert.deepEqual(sent.map(([, v]) => v), [51, 52, 53], "each press reaches the host once");
});
