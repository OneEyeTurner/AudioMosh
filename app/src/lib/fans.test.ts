// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { CHEER_MS, Cheers, MAX_CHEERS_KEPT, moodOf } from "./fans.ts";

test("an alien dances while its member loves the song on stage, cheering first", () => {
  assert.equal(moodOf(false, false), "idle");
  assert.equal(moodOf(false, true), "idle", "a cheer ends with the love");
  assert.equal(moodOf(true, true), "cheer");
  assert.equal(moodOf(true, false), "dance");
  assert.equal(moodOf(false, false, true), "bob", "won over, it bobs along");
  assert.equal(moodOf(true, false, true), "dance", "loving it itself beats being won over");
  assert.equal(moodOf(true, true, true), "cheer");
  assert.equal(moodOf(false, true, true), "bob", "a cheer ends with the love");
  assert.ok(CHEER_MS > 0 && CHEER_MS <= 2000, "a short cheer");
});

test("a member cheers once per song", () => {
  const c = new Cheers();
  assert.equal(c.first("ann", ""), false, "no song on stage");
  assert.equal(c.first("ann", "night drive"), true);
  assert.equal(c.first("ann", "night drive"), false, "off and on again");
  assert.equal(c.first("bo", "night drive"), true, "another member");
  assert.equal(c.first("ann", "second wind"), true, "the next song");
  assert.equal(c.first("ann", "night drive"), false, "the stage came back to it");
  c.clear();
  assert.equal(c.first("ann", "night drive"), true, "a new room");
});

test("in Multi an alien cheers when its flag turns on, not each time another seat's song changes", () => {
  const c = new Cheers();
  assert.equal(c.cheer("ann", true, null), true, "the flag turns on");
  assert.equal(c.cheer("ann", true, null), false, "it stays on while another seat's song changes");
  assert.equal(c.cheer("ann", false, null), false, "it goes off");
  assert.equal(c.cheer("ann", true, null), true, "it turns on again");
  assert.equal(c.cheer("bo", true, "night drive"), true, "one stage song: once per song");
  assert.equal(c.cheer("bo", true, null), false, "the room turns to Multi with bo's flag still on");
  c.clear();
  assert.equal(c.cheer("ann", true, null), true, "a new room");
});

test("a flag that stays on as the room leaves Multi marks the song without a second cheer", () => {
  const c = new Cheers();
  assert.equal(c.cheer("ann", true, null), true, "Multi, the first seat on night drive: the flag turns on");
  assert.equal(c.cheer("ann", true, "night drive"), false, "one song on stage, night drive, the flag still on");
  assert.equal(c.cheer("ann", false, "night drive"), false, "it goes off");
  assert.equal(c.cheer("ann", true, "night drive"), false, "on again for the same song");
  assert.equal(c.cheer("ann", true, "second wind"), true, "the next song");
});

test("flags that are on forget the oldest past the limit", () => {
  const c = new Cheers();
  for (let i = 0; i < MAX_CHEERS_KEPT; i++) assert.equal(c.cheer(`peer ${i}`, true, null), true);
  assert.equal(c.cheer("one more", true, null), true);
  assert.equal(c.cheer("peer 1", true, null), false, "a newer flag is kept");
  assert.equal(c.cheer("peer 0", true, null), true, "the oldest was forgotten");
});

test("cheers forget the oldest past the limit", () => {
  const c = new Cheers();
  for (let i = 0; i < MAX_CHEERS_KEPT; i++) assert.equal(c.first("ann", `song ${i}`), true);
  assert.equal(c.first("ann", "one more"), true);
  assert.equal(c.first("ann", "song 0"), true, "the oldest was forgotten");
  assert.equal(c.first("ann", `song ${MAX_CHEERS_KEPT - 1}`), false, "a newer one is kept");
});
