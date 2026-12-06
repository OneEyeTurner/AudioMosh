// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { CLICK_GUARD_MS, INVALID_LINK, linkMessage, tooSoon } from "./invite.ts";

test("a link that does not parse says so wherever the app is", () => {
  for (const phase of ["lobby", "connecting", "room"]) {
    assert.deepEqual(linkMessage("invalid", phase), { text: INVALID_LINK, kind: "error" });
  }
});

test("in the lobby a link shows as the pending invite, with no toast", () => {
  assert.equal(linkMessage("pending", "lobby"), null);
  assert.equal(linkMessage("offered", "lobby"), null);
  assert.equal(linkMessage("same", "lobby"), null);
});

test("in a room a new link waits, and the app says to leave first", () => {
  for (const phase of ["connecting", "room"]) {
    for (const arrived of ["pending", "offered"]) {
      assert.match(linkMessage(arrived, phase).text, /Leave this room to use it/);
    }
    assert.equal(linkMessage("same", phase), null);
  }
});

test("a click right after the invites change is ignored", () => {
  assert.equal(tooSoon(1000, 1000), true);
  assert.equal(tooSoon(1000, 1000 + CLICK_GUARD_MS - 1), true);
  assert.equal(tooSoon(1000, 1000 + CLICK_GUARD_MS), false);
});
