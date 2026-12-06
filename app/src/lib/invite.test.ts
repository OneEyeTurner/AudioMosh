// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { CLICK_GUARD_MS, EMPTY_INBOX, INVALID_LINK, lapseDelay, linkMessage, newer, tooSoon } from "./invite.ts";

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

const card = (id, lapsesInMs) => ({ id, host: "0000 0000 0000 0000", atMs: 0, lapsesInMs });

test("the card goes just after the first invite on screen lapses", () => {
  assert.equal(lapseDelay(EMPTY_INBOX), null);
  assert.equal(lapseDelay({ pending: card(1, 5000), offered: null, version: 1 }), 5100);
  assert.equal(lapseDelay({ pending: card(1, 5000), offered: card(2, 9000), version: 2 }), 5100);
  assert.equal(lapseDelay({ pending: card(1, 0), offered: null, version: 1 }), 100);
});

test("a view that a newer one overtook is dropped", () => {
  const shown = { pending: card(2, 1000), offered: null, version: 3 };
  assert.equal(newer({ ...EMPTY_INBOX, version: 2 }, shown), false);
  assert.equal(newer({ ...EMPTY_INBOX, version: 3 }, shown), true);
  assert.equal(newer({ ...EMPTY_INBOX, version: 4 }, shown), true);
});
