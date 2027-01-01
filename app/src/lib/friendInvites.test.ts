// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { moreInvitesLine, leaveRoomLabel, countLine, foldRows, inviteSentence, moreRowsLabel, search, settleFriendCards, whereLine } from "./friendInvites.ts";

const friend = (name, handle = name) => ({ key: name, name, handle, picture: null });
const invite = (id, expiresMs) => ({ from: friend(id), to: { kind: "own" }, count: 2, cap: 16, expiresMs });

test("a row says where the friend is, with a host's name isolated", () => {
  assert.equal(whereLine({ kind: "open" }), "AudioMosh open");
  assert.equal(whereLine({ kind: "room", host: "Miro" }), "In \u2068Miro\u2069's room");
  assert.equal(whereLine({ kind: "room", host: null }), "In a room");
});

test("a search keeps the friends whose name or handle holds it, in order", () => {
  const list = [friend("Echo", "echo.fm"), friend("Juno", "junebug"), friend("Pax", "TECHNO")];
  assert.deepEqual(search(list, " EC ").map((f) => f.name), ["Echo", "Pax"]);
  assert.deepEqual(search(list, "bug").map((f) => f.name), ["Juno"]);
  assert.deepEqual(search(list, "zz"), []);
  assert.deepEqual(search(list, "  "), list);
  assert.equal(countLine(0), "No friends found");
  assert.equal(countLine(1), "1 friend found");
  assert.equal(countLine(3), "3 friends found");
});

test("a section shows eight rows until it is opened", () => {
  const rows = Array.from({ length: 11 }, (_, i) => i);
  assert.deepEqual(foldRows(rows.slice(0, 8), false), { shown: rows.slice(0, 8), hidden: 0 });
  assert.deepEqual(foldRows(rows, false), { shown: rows.slice(0, 8), hidden: 3 });
  assert.deepEqual(foldRows(rows, true), { shown: rows, hidden: 0 });
  assert.equal(moreRowsLabel(3), "Show 3 more");
});

test("an invite says whose room it is to, and warns of a wait only when the host is a stranger", () => {
  const said = (to) => {
    const s = inviteSentence(to);
    return [`${s.before}${s.host ?? ""}${s.after}`, s.mayWait];
  };
  assert.deepEqual(said({ kind: "own" }), ["invited you to their room", false]);
  assert.deepEqual(said({ kind: "member", host: "Ada" }), ["invited you to Ada's room", false]);
  assert.deepEqual(said({ kind: "member", host: null }), ["invited you to a room", true]);
});

test("a host's second press says how many it closes the room for", () => {
  assert.equal(leaveRoomLabel(1, null), "Join and end your room for 1 other?");
  assert.equal(leaveRoomLabel(2, null), "Join and end your room for 2 others?");
  assert.match(leaveRoomLabel(2, "Bix"), /^Join and hand your room to .?Bix.?\?$/u);
});

const keys = (cards) => cards.map((i) => i.from.key);

test("an invite is gone from the moment it expires, and the next look is at the next expiry", () => {
  const list = [invite("past", 99), invite("now", 100), invite("later", 170), invite("soon", 101)];
  const { cards, waitMs } = settleFriendCards(list, [], 100);
  assert.deepEqual(keys(cards), ["later", "soon"]);
  assert.equal(waitMs, 1);
  assert.deepEqual(settleFriendCards([invite("past", 99)], [], 100), { cards: [], moved: false, waitMs: null });
});

test("the cards move when one expires, comes or changes place, and not when one is renewed", () => {
  const list = [invite("top", 100), invite("lower", 200)];
  const shown = settleFriendCards(list, [], 50).cards;
  assert.equal(settleFriendCards(list, shown, 99).moved, false);
  // Rust said nothing: the clock alone took the top card away, and the lower one shifts up.
  assert.equal(settleFriendCards(list, shown, 100).moved, true);
  assert.equal(settleFriendCards([...list, invite("third", 300)], shown, 99).moved, true);
  assert.equal(settleFriendCards([list[1], list[0]], shown, 99).moved, true);
  assert.equal(settleFriendCards([invite("top", 400), list[1]], shown, 99).moved, false);
});

test("the line under a room's invite cards counts the ones behind them", () => {
  assert.equal(moreInvitesLine(1), "1 more invite waits behind these.");
  assert.equal(moreInvitesLine(2), "2 more invites wait behind these.");
});
