// Run with `npm test` (node --test). No TypeScript-only syntax; imports use the .ts extension.
import { test } from "node:test";
import assert from "node:assert/strict";
import { CATEGORIES, LABEL, ENTRY, moveTo, opening } from "./categories.ts";

test("every category has a label", () => {
  for (const c of CATEGORIES) assert.ok(LABEL[c].length > 0);
});

test("arrows move to the next and previous category and wrap", () => {
  assert.equal(moveTo("profile", "ArrowDown"), "audio");
  assert.equal(moveTo("profile", "ArrowRight"), "audio");
  assert.equal(moveTo("audio", "ArrowUp"), "profile");
  assert.equal(moveTo("audio", "ArrowLeft"), "profile");
  assert.equal(moveTo("about", "ArrowDown"), "profile");
  assert.equal(moveTo("profile", "ArrowUp"), "about");
});

test("Home and End jump to the ends", () => {
  assert.equal(moveTo("rooms", "Home"), "profile");
  assert.equal(moveTo("rooms", "End"), "about");
});

test("other keys move nowhere", () => {
  for (const k of ["Tab", "Enter", " ", "a", "PageDown"]) assert.equal(moveTo("audio", k), null);
});

test("an entry wins over the last category", () => {
  assert.equal(opening("alien", "about"), ENTRY.alien.category);
  assert.equal(opening("library", "audio"), "library");
});

test("without an entry, Settings reopens on the last category", () => {
  assert.equal(opening(null, "rooms"), "rooms");
});
