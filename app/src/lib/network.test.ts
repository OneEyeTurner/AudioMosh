// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BUFFERS, hearLine, networkView, nudgeText, parseNetwork, pctText, switchDisabled, tripText } from "./network.ts";

test("the line under the switch says the delay, the wait or the reason", () => {
  assert.equal(hearLine(false, { kind: "idle" }), "");
  assert.equal(hearLine(true, { kind: "idle" }), "Starts when an app you share is on stage.");
  assert.equal(hearLine(true, { kind: "on", heardMs: 320 }), "You hear your music 320 ms late.");
  assert.equal(hearLine(false, { kind: "blocked", why: "windows" }), "Not on Windows yet.");
});

test("a Discord share says why it is off and that it comes back by itself", () => {
  assert.equal(hearLine(true, { kind: "blocked", why: "discordShare" }), "Off while a Discord screen share with audio is on: its viewers would hear your music twice. It comes back by itself when the share ends.");
});

test("a reason with no sentence of its own says what you hear and how to try again", () => {
  assert.equal(hearLine(true, { kind: "blocked", why: "failed" }), "AudioMosh could not quiet your player, so you hear it as usual. To try again, turn this off and on.");
  assert.equal(hearLine(true, { kind: "blocked", why: "noSound" }), "Waiting for sound to play back. Until then you hear your player as usual.");
});

test("Windows and macOS say so from the start and disable the switch", () => {
  const s = { hearWithRoom: false, nudgeMs: 0, buffer: "balanced" };
  for (const [os, line] of [["windows", "Not on Windows yet."], ["macos", "Not on macOS yet."]]) {
    const { status } = networkView(s, os, { kind: "idle" }, null);
    assert.ok(switchDisabled(status), os);
    assert.equal(hearLine(false, status), line);
  }
  for (const os of ["linux", ""]) assert.ok(!switchDisabled(networkView(s, os, { kind: "idle" }, null).status), os);
  // Off and on is the way to try again, so a reason that can pass leaves the switch working.
  for (const why of ["discordShare", "cannotMove", "notAnApp", "noSound", "failed"]) assert.ok(!switchDisabled({ kind: "blocked", why }), why);
});

test("a negative nudge is at the floor unless my own late copy has delay to give", () => {
  const floor = (nudgeMs, heard) => networkView({ hearWithRoom: true, nudgeMs, buffer: "low" }, "linux", heard, null).atFloor;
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
  assert.equal(tripText({ kind: "direct", rttMs: 48 }), "48 ms, direct");
  assert.equal(tripText({ kind: "direct", rttMs: 0 }), "Under 1 ms, direct");
  assert.equal(tripText({ kind: "relay", rttMs: 184, name: "euw1" }), "184 ms, through the relay euw1");
  assert.equal(tripText({ kind: "relay", rttMs: 184, name: "" }), "184 ms, through a relay");
  assert.equal(pctText(0), "none");
  assert.equal(pctText(0.04), "under 0.1 %");
  assert.equal(pctText(2.34), "2.3 %");
  assert.equal(pctText(14.6), "15 %");
});

test("a figure that is missing says why", () => {
  assert.equal(tripText({ kind: "hosting" }), "You host this room, so there is no trip to measure.");
  assert.equal(tripText({ kind: "down" }), "There is no connection to the host to measure right now.");
  assert.equal(pctText(null), "Counting");
});

test("a reading parses whole, and a figure that does not parse is missing", () => {
  const good = { trip: { kind: "relay", rttMs: 184, name: "euw1" }, heard: { loss: { lostPct: 2.4, latePct: 0 }, bufferMs: 322, targetMs: 350 }, outputMs: 160, wireless: true };
  assert.deepEqual(parseNetwork(good), good);
  const host = { trip: { kind: "hosting" }, heard: { loss: null, bufferMs: 204, targetMs: 200 }, outputMs: null, wireless: null };
  assert.deepEqual(parseNetwork(host), host);
  const bad = { trip: { kind: "direct", rttMs: -4 }, heard: { loss: { lostPct: NaN, latePct: 0 }, bufferMs: 204, targetMs: 200 }, outputMs: "38", wireless: "no" };
  assert.deepEqual(parseNetwork(bad), { trip: { kind: "down" }, heard: { loss: null, bufferMs: 204, targetMs: 200 }, outputMs: null, wireless: null });
  assert.equal(parseNetwork({ ...good, heard: { bufferMs: 1.5, targetMs: 200 } }).heard, null);
  for (const v of [null, "nope", 3]) assert.equal(parseNetwork(v), null);
});
