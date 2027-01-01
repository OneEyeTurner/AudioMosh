// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BUFFERS, clampNudge, hearLine, nudgeText, pathText, pctText } from "./network.ts";

test("the line under the switch says the delay, the wait or the reason", () => {
  assert.equal(hearLine(false, { kind: "idle" }), "");
  assert.equal(hearLine(true, { kind: "idle" }), "Starts when an app you share is on stage.");
  assert.equal(hearLine(true, { kind: "on", heardMs: 320 }), "You hear your music 320 ms late.");
  assert.equal(hearLine(false, { kind: "blocked", why: "windows" }), "Not on Windows yet.");
  assert.match(hearLine(true, { kind: "blocked", why: "discordShare" }), /Discord screen share/);
});

test("a nudge reads as later or earlier and stays on its steps", () => {
  assert.equal(nudgeText(0), "No nudge");
  assert.equal(nudgeText(250), "250 ms later");
  assert.equal(nudgeText(-40), "40 ms earlier");
  assert.equal(clampNudge(254), 250);
  assert.equal(clampNudge(900), 400);
  assert.equal(clampNudge(-500), -100);
});

test("the buffer choices keep today's 200 ms as Balanced", () => {
  assert.deepEqual(BUFFERS.map((b) => b.ms), [120, 200, 350]);
  assert.equal(BUFFERS.find((b) => b.key === "balanced").ms, 200);
});

test("the readout names the path and a share of packets", () => {
  assert.equal(pathText({ kind: "direct" }), "direct");
  assert.equal(pathText({ kind: "relay", name: "euw1" }), "through the relay euw1");
  assert.equal(pctText(0), "none");
  assert.equal(pctText(0.04), "under 0.1 %");
  assert.equal(pctText(2.34), "2.3 %");
  assert.equal(pctText(14.6), "15 %");
});
