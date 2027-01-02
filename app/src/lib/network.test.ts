// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BUFFERS, hearLine, networkView, nudgeText, pathText, pctText, switchDisabled } from "./network.ts";

test("the line under the switch says the delay, the wait or the reason", () => {
  assert.equal(hearLine(false, { kind: "idle" }), "");
  assert.equal(hearLine(true, { kind: "idle" }), "Starts when an app you share is on stage.");
  assert.equal(hearLine(true, { kind: "on", heardMs: 320 }), "You hear your music 320 ms late.");
  assert.equal(hearLine(false, { kind: "blocked", why: "windows" }), "Not on Windows yet.");
  assert.match(hearLine(true, { kind: "blocked", why: "discordShare" }), /Discord screen share/);
});

test("a reason with no sentence of its own says what you hear and how to try again", () => {
  assert.equal(hearLine(true, { kind: "blocked", why: "failed" }), "AudioMosh could not quiet your player, so you hear it as usual. To try again, turn this off and on.");
  assert.equal(hearLine(true, { kind: "blocked", why: "noSound" }), "Waiting for sound to play back. Until then you hear your player as usual.");
});

test("Windows and macOS say so from the start and disable the switch", () => {
  const s = { hearWithRoom: false, nudgeMs: 0, buffer: "balanced" };
  for (const [os, line] of [["windows", "Not on Windows yet."], ["macos", "Not on macOS yet."]]) {
    const { status } = networkView(s, os, { kind: "idle" });
    assert.ok(switchDisabled(status), os);
    assert.equal(hearLine(false, status), line);
  }
  for (const os of ["linux", ""]) assert.ok(!switchDisabled(networkView(s, os, { kind: "idle" }).status), os);
  // Off and on is the way to try again, so a reason that can pass leaves the switch working.
  for (const why of ["discordShare", "cannotMove", "notAnApp", "noSound", "failed"]) assert.ok(!switchDisabled({ kind: "blocked", why }), why);
});

test("a negative nudge is at the floor unless my own late copy has delay to give", () => {
  const floor = (nudgeMs, heard) => networkView({ hearWithRoom: true, nudgeMs, buffer: "low" }, "linux", heard).atFloor;
  assert.equal(floor(-10, { kind: "idle" }), true);
  assert.equal(floor(0, { kind: "idle" }), false);
  assert.equal(floor(200, { kind: "idle" }), false);
  assert.equal(floor(-50, { kind: "on", heardMs: 270, atFloor: false }), false);
  assert.equal(floor(-100, { kind: "on", heardMs: 200, atFloor: true }), true);
});

test("a nudge reads as later or earlier", () => {
  assert.equal(nudgeText(0), "No nudge");
  assert.equal(nudgeText(250), "250 ms later");
  assert.equal(nudgeText(-40), "40 ms earlier");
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
