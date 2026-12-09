// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { MAX_STAGE, freeSeatsText, levelOnOwnRow, seatLayout, seatLevelNote, seatLevelWhy, setByText, stageChip } from "./seats.ts";

test("one seat keeps today's card at any width", () => {
  assert.deepEqual(seatLayout(1, 1000), { hero: true, columns: 1, cover: 112 });
  assert.deepEqual(seatLayout(1, 400), { hero: true, columns: 1, cover: 76 });
  assert.equal(seatLayout(0, 1000).hero, true, "an empty stage draws no tile");
});

test("two seats stand in two columns with an 84 px cover", () => {
  assert.deepEqual(seatLayout(2, 520), { hero: false, columns: 2, cover: 84 });
  assert.deepEqual(seatLayout(2, 1200), { hero: false, columns: 2, cover: 84 });
});

test("three or four seats stand in one row from 860 px, else two by two", () => {
  assert.deepEqual(seatLayout(3, 860), { hero: false, columns: 3, cover: 60 });
  assert.deepEqual(seatLayout(4, 860), { hero: false, columns: 4, cover: 60 });
  assert.deepEqual(seatLayout(4, 859), { hero: false, columns: 2, cover: 60 });
  assert.deepEqual(seatLayout(3, 520), { hero: false, columns: 2, cover: 60 });
});

test("under 520 px the tiles stack", () => {
  for (const n of [2, 3, 4]) assert.equal(seatLayout(n, 519).columns, 1, `${n} seats`);
  assert.equal(seatLayout(4, 519).cover, 60);
});

test("Your level takes its own row under 520 px", () => {
  assert.equal(levelOnOwnRow(519), true);
  assert.equal(levelOnOwnRow(520), false);
});

test("the chip and the free-seat strip count the seats", () => {
  assert.equal(MAX_STAGE, 4);
  assert.equal(stageChip(2), "Multi · 2 of 4");
  assert.equal(freeSeatsText(0), "4 free seats");
  assert.equal(freeSeatsText(1), "3 free seats");
  assert.equal(freeSeatsText(3), "1 free seat");
  assert.equal(freeSeatsText(4), null, "no strip when the stage is full");
});

test("a seat level says who hears it, and who sets it", () => {
  assert.equal(seatLevelNote(false), "everyone hears this");
  assert.equal(seatLevelNote(true), "everyone else hears this");
  assert.equal(seatLevelWhy("Bo"), "Bo or the host sets this level");
  assert.equal(setByText("Ada"), "Set by Ada");
});
