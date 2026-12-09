// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { BAR_STYLES } from "./bars.ts";
import { DEFAULT_SETTINGS } from "./settings.ts";
import { LOOKS, LOOK_LABEL, PARTS, SHAPE, VISUALS, isVisual, lookOf, lookPatch, nextLook, seatLook } from "./visuals.ts";

const apply = (s, patch) => ({ ...s, ...patch });

test("a new member sees Halo + Ribbons", () => {
  assert.equal(lookOf(DEFAULT_SETTINGS), "haloRibbons");
});

test("the picker offers the seven visuals and the four bar styles, each named once", () => {
  assert.equal(LOOKS.length, 11);
  assert.deepEqual([...LOOKS].sort(), [...VISUALS, ...BAR_STYLES].sort());
  assert.equal(new Set(LOOKS.map((l) => LOOK_LABEL[l])).size, 11, "no two looks share a label");
  assert.equal(LOOK_LABEL.haloRibbons, "Halo + Ribbons");
  assert.equal(LOOKS[0], "haloRibbons", "the default comes first");
});

test("every look saves and reads back as itself, from any earlier choice", () => {
  for (const before of LOOKS) {
    const start = apply(DEFAULT_SETTINGS, lookPatch(before));
    for (const look of LOOKS) {
      assert.equal(lookOf(apply(start, lookPatch(look))), look, `${before} to ${look}`);
    }
  }
});

test("picking a visual leaves the bar style, and picking bars brings the style back", () => {
  const wave = apply(DEFAULT_SETTINGS, lookPatch("wave"));
  const halo = apply(wave, lookPatch("halo"));
  assert.equal(halo.stageBars, "wave", "an older build still shows the style chosen last");
  assert.equal(lookOf(halo), "halo");
  assert.equal(lookOf(apply(halo, { stageVisual: "bars" })), "wave");
  assert.deepEqual(lookPatch("peaks"), { stageVisual: "bars", stageBars: "peaks" });
  assert.deepEqual(lookPatch("river"), { stageVisual: "river" });
});

test("the button visits all eleven looks and comes back to where it began", () => {
  for (const first of LOOKS) {
    const seen = [];
    let look = first;
    do {
      seen.push(look);
      look = nextLook(look);
    } while (look !== first && seen.length < 20);
    assert.equal(look, first);
    assert.deepEqual([...seen].sort(), [...LOOKS].sort(), `from ${first}`);
  }
});

test("a look is a visual exactly when it is not a bar style", () => {
  for (const look of LOOKS) assert.equal(isVisual(look), !BAR_STYLES.includes(look), look);
});

test("every visual says what room it needs on the card", () => {
  assert.deepEqual(Object.keys(SHAPE).sort(), [...VISUALS].sort());
  // What the owner signed off on for each visual.
  assert.deepEqual(SHAPE.ribbons, { ring: false, under: true, thump: false });
  assert.deepEqual(SHAPE.halo, { ring: true, under: false, thump: true });
  assert.deepEqual(SHAPE.moons, { ring: true, under: false, thump: false });
  assert.deepEqual(SHAPE.sparks, { ring: true, under: false, thump: false });
  assert.deepEqual(SHAPE.aurora, { ring: false, under: false, thump: false });
  assert.deepEqual(SHAPE.river, { ring: false, under: true, thump: false });
});

test("Halo + Ribbons needs what each of its parts needs", () => {
  assert.deepEqual(PARTS.haloRibbons, ["ribbons", "halo"], "the ribbons go behind the halo");
  assert.deepEqual(SHAPE.haloRibbons, { ring: true, under: true, thump: true });
});

test("a seat in Multi draws plain bars for a visual and keeps a bar style", () => {
  for (const look of LOOKS) assert.equal(seatLook(look), isVisual(look) ? "bars" : look, look);
});
