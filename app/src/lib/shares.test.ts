// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { settleShare, syncShares } from "./shares.ts";

const spotify = { id: 1, label: "Spotify", kind: "apps" };
// An app share that is live, set to pause, and holding my player paused.
const book = () => ({
  shares: [{ ...spotify, state: "live", reason: "" }],
  handoff: { 1: { policy: "pause", held: "paused" } },
  showPlaying: { 1: true },
});

test("a share keeps its hand-off through the gap after I rejoin under a new index", () => {
  const b = book();
  // The new host's Welcome lists me with no sources, until the engine restates them.
  syncShares(b, []);
  assert.equal(b.shares[0].state, "ended");
  syncShares(b, [spotify]);
  assert.deepEqual(b.shares, [{ ...spotify, state: "live", reason: "" }]);
  // The engine paused my player through the gap: the row shows it, and its controls stay.
  assert.deepEqual(b.handoff[1], { policy: "pause", held: "paused" });
  assert.equal(b.showPlaying[1], true);
});

test("a share's settings go when it stops", () => {
  const b = book();
  settleShare(b, b.shares[0], "by you", true);
  assert.deepEqual(b.shares, [{ ...spotify, state: "stopped", reason: "by you" }]);
  assert.deepEqual(b.handoff, {});
  assert.deepEqual(b.showPlaying, {});
  // Once the room drops it, the stopped row ends and keeps its reason.
  syncShares(b, []);
  assert.deepEqual(b.shares, [{ ...spotify, state: "ended", reason: "by you" }]);
});

test("a share the engine stopped after the room dropped it ends with the engine's reason", () => {
  const b = book();
  syncShares(b, []);
  settleShare(b, b.shares[0], "The app quit.", false);
  assert.deepEqual(b.shares, [{ ...spotify, state: "ended", reason: "The app quit." }]);
  assert.deepEqual(b.handoff, {});
});

test("a new share under an id that ended is live with no reason", () => {
  const b = book();
  settleShare(b, b.shares[0], "by you", false);
  syncShares(b, [{ id: 1, label: "Tone 440 Hz", kind: "device" }]);
  assert.deepEqual(b.shares, [{ id: 1, label: "Tone 440 Hz", kind: "device", state: "live", reason: "" }]);
});
