// Run with `npm test` (node --test). No TypeScript-only syntax; imports use the .ts extension.
import { test } from "node:test";
import assert from "node:assert/strict";
import { CATEGORIES, LABEL, ENTRY, moveTo, opening, shown } from "./categories.ts";

test("every category has a label", () => {
  for (const c of CATEGORIES) assert.ok(LABEL[c].length > 0);
});

test("Discord is listed only when it has something to show", () => {
  assert.deepEqual(shown(true), [...CATEGORIES]);
  assert.deepEqual(shown(false), CATEGORIES.filter((c) => c !== "discord"));
});

test("arrows move to the next and previous category and wrap", () => {
  const list = shown(true);
  assert.equal(moveTo(list, "profile", "ArrowDown"), "audio");
  assert.equal(moveTo(list, "profile", "ArrowRight"), "audio");
  assert.equal(moveTo(list, "audio", "ArrowUp"), "profile");
  assert.equal(moveTo(list, "audio", "ArrowLeft"), "profile");
  assert.equal(moveTo(list, "about", "ArrowDown"), "profile");
  assert.equal(moveTo(list, "profile", "ArrowUp"), "about");
});

test("moves skip a hidden Discord", () => {
  const list = shown(false);
  assert.equal(moveTo(list, "appearance", "ArrowDown"), "about");
  assert.equal(moveTo(list, "about", "ArrowUp"), "appearance");
});

test("Home and End jump to the ends", () => {
  const list = shown(true);
  assert.equal(moveTo(list, "rooms", "Home"), "profile");
  assert.equal(moveTo(list, "rooms", "End"), "about");
});

test("other keys move nowhere", () => {
  const list = shown(true);
  for (const k of ["Tab", "Enter", " ", "a", "PageDown"]) assert.equal(moveTo(list, "audio", k), null);
});

test("a category that is not listed moves as if it were the first", () => {
  const list = shown(false);
  assert.equal(moveTo(list, "discord", "ArrowDown"), "audio");
});

test("an entry wins over the last category", () => {
  const list = shown(true);
  assert.equal(opening("alien", "about", list), ENTRY.alien.category);
  assert.equal(opening("library", "audio", list), "library");
});

test("without an entry, Settings reopens on the last category", () => {
  assert.equal(opening(null, "rooms", shown(true)), "rooms");
});

test("a last category that is hidden falls back to the first", () => {
  assert.equal(opening(null, "discord", shown(false)), "profile");
});
