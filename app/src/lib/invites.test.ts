// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { CARD_HOLD_MS, CROWDED_OUT_MOST, EMPTY_GATE, copiedText, crowdedOutLine, linkLine, linkName, liveInvites, nextSettle, settleCards } from "./invites.ts";

const fmt = (ms) => `t${ms}`;
const knock = (id, name = "Ada") => ({
  id,
  name,
  device: "3fa2 c1d0 9b7e 44a1",
  invite: 1,
  inviteLabel: null,
  friend: null,
  inviteCreatedMs: 0,
  kickedBefore: false,
  sameName: false,
});
const invite = (over = {}) => ({ id: 1, label: null, createdMs: 5, expiresMs: 900, onePerson: false, uses: 0, approval: true, ...over });

test("the toast says when the link expires and who may use it", () => {
  const c = { id: 1, expiresMs: 900, approval: true, onePerson: false, discord: false };
  assert.equal(copiedText(c, fmt), "Invite link copied. It expires at t900, and people must ask to join.");
  assert.equal(
    copiedText({ ...c, expiresMs: null, approval: false }, fmt),
    "Invite link copied. It works until the room closes, and anyone with it can join.",
  );
  assert.equal(
    copiedText({ ...c, onePerson: true, discord: true }, fmt),
    "Copied for Discord. It expires at t900, lets one person in, and they must ask to join.",
  );
  assert.equal(
    copiedText({ ...c, onePerson: true, approval: false }, fmt),
    "Invite link copied. It expires at t900, and lets one person in without asking.",
  );
});

test("a link is named by its label or by when it was made", () => {
  assert.equal(linkName("Ada's link", 5, fmt), "Ada's link");
  assert.equal(linkName(null, 5, fmt), "Link made at t5");
  assert.equal(linkName(null, null, fmt), "A link that is gone");
});

test("the line for people who could not ask counts them, and stops at ten", () => {
  const rest = "tried to join, but too many others are waiting. Admit or deny someone, or turn off a link.";
  assert.equal(crowdedOutLine(0), null);
  assert.equal(crowdedOutLine(1), `1 person ${rest}`);
  assert.equal(crowdedOutLine(9), `9 people ${rest}`);
  assert.equal(crowdedOutLine(CROWDED_OUT_MOST), `10 or more people ${rest}`);
});

test("the list line says expiry, approval and uses", () => {
  assert.equal(linkLine(invite({ label: "Ada's link", uses: 2 }), fmt), "Ada's link · expires t900 · asks you · 2 joined");
  assert.equal(linkLine(invite({ expiresMs: null, approval: false }), fmt), "Link made at t5 · no expiry · lets anyone in · nobody yet");
  assert.equal(linkLine(invite({ onePerson: true, uses: 1 }), fmt), "Link made at t5 · expires t900 · asks you · one person · 1 joined");
});

test("an invite past its expiry leaves the list without waiting for the gate", () => {
  const g = { ...EMPTY_GATE, invites: [invite({ id: 1, expiresMs: 900 }), invite({ id: 2, expiresMs: null })] };
  assert.deepEqual(liveInvites(g, 899).map((i) => i.id), [1, 2]);
  assert.deepEqual(liveInvites(g, 900).map((i) => i.id), [2]);
});

test("cards keep their order, new ones go at the bottom, and a gone card holds its space", () => {
  let s = settleCards([], [knock(1), knock(2)], 0);
  assert.deepEqual(s.map((c) => c.id), [1, 2]);
  // The gate's order changes nothing on screen.
  s = settleCards(s, [knock(3), knock(2), knock(1)], 10);
  assert.deepEqual(s.map((c) => c.id), [1, 2, 3]);
  // Card 1 goes: its space stays for a moment.
  s = settleCards(s, [knock(2), knock(3)], 100);
  assert.deepEqual(s.map((c) => [c.id, c.knock === null]), [[1, true], [2, false], [3, false]]);
  assert.equal(s[0].goneAt, 100);
  assert.equal(nextSettle(s, 100), CARD_HOLD_MS);
  assert.equal(nextSettle(s, 600), CARD_HOLD_MS - 500);
  // A later change keeps the placeholder until its time is up.
  s = settleCards(s, [knock(2, "Bo"), knock(3)], 500);
  assert.deepEqual(s.map((c) => c.id), [1, 2, 3]);
  assert.equal(s[1].knock.name, "Bo", "a card shows the knock's latest details");
  s = settleCards(s, [knock(2), knock(3)], 100 + CARD_HOLD_MS);
  assert.deepEqual(s.map((c) => c.id), [2, 3]);
  assert.equal(nextSettle(s, 2000), null);
  // A knock that comes back with the same id is a card again, in its old place.
  s = settleCards([{ id: 4, knock: null, goneAt: 0 }, ...s], [knock(2), knock(3), knock(4)], 10);
  assert.deepEqual(s.map((c) => [c.id, c.knock !== null]), [[4, true], [2, true], [3, true]]);
});
