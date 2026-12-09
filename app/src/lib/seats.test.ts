// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { MAX_STAGE, freeSeatsText, holdsStage, levelOnOwnRow, seatLayout, seatLevelNote, seatLevelWhy, setByText, stageChip } from "./seats.ts";

test("one seat keeps today's card at any width", () => {
  assert.deepEqual(seatLayout(1, 1000), { hero: true, columns: 1, cover: 112, compact: false });
  assert.deepEqual(seatLayout(1, 400), { hero: true, columns: 1, cover: 76, compact: false });
  assert.equal(seatLayout(0, 1000).hero, true, "an empty stage draws no tile");
});

test("two seats stand in two columns with an 84 px cover", () => {
  assert.deepEqual(seatLayout(2, 520), { hero: false, columns: 2, cover: 84, compact: false });
  assert.deepEqual(seatLayout(2, 1200), { hero: false, columns: 2, cover: 84, compact: false });
});

test("three or four seats stand in one row from 860 px, else two by two", () => {
  assert.deepEqual(seatLayout(3, 860), { hero: false, columns: 3, cover: 60, compact: false });
  assert.deepEqual(seatLayout(4, 860), { hero: false, columns: 4, cover: 60, compact: false });
  assert.deepEqual(seatLayout(4, 859), { hero: false, columns: 2, cover: 60, compact: false });
  assert.deepEqual(seatLayout(3, 520), { hero: false, columns: 2, cover: 60, compact: false });
});

test("under 520 px the seats stack as compact rows with a 48 px cover", () => {
  for (const n of [2, 3, 4]) assert.deepEqual(seatLayout(n, 519), { hero: false, columns: 1, cover: 48, compact: true }, `${n} seats`);
  assert.deepEqual(seatLayout(2, 446), { hero: false, columns: 1, cover: 48, compact: true }, "the card in the 1100 px window");
});

test("a compact row is only for a narrow card with two or more seats", () => {
  assert.equal(seatLayout(1, 300).compact, false, "one seat keeps the hero card");
  assert.equal(seatLayout(2, 520).compact, false);
  assert.equal(seatLayout(4, 1200).compact, false);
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

test("a member holds the stage in any seat, and only while it sits there", () => {
  const seat = (member) => ({ key: { member, source: 1 } });
  const multi = { stage: { member: 2 }, seats: [seat(2), seat(0), seat(3)] };
  assert.deepEqual([0, 1, 2, 3].map((m) => holdsStage(multi, m)), [true, false, true, true]);
  assert.equal(holdsStage({ stage: { member: 1 }, seats: [seat(1)] }, 1), true, "the one stage outside Multi");
  assert.equal(holdsStage({ stage: null, seats: [] }, 0), false, "an empty stage");
});
