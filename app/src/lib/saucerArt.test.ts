// Run with `npm test` (node --test). Pure: the drawing is markup, so the tests read the markup.
import { test } from "node:test";
import assert from "node:assert/strict";
import { SAUCER_SHAPES, SAUCER_SHAPE_SLOTS, fromOld, tileLook } from "./saucer.ts";
import { RIM, drawSaucer } from "./saucerArt.ts";

const BASE = fromOld({ hull: "classic", paint: "cobalt", lights: "chasers", dome: "bubble", trim: "none" } as never);

test("every option of every slot draws, with no inline style (the app's CSP drops it)", () => {
  for (const slot of SAUCER_SHAPE_SLOTS) {
    for (const o of SAUCER_SHAPES[slot]) {
      const art = drawSaucer(tileLook(BASE, slot, o.id), "t0", 3);
      for (const [part, markup] of Object.entries(art)) {
        if (typeof markup !== "string") continue;
        assert.doesNotMatch(markup, /\sstyle=/, `${slot}:${o.id} ${part}`);
      }
      assert.ok(RIM[tileLook(BASE, slot, o.id).hull], `${slot}:${o.id} has a rim`);
    }
  }
});

test("only a trail draws outside the box, and only in its own markup", () => {
  assert.equal(drawSaucer(tileLook(BASE, "trail", "none"), "t0", 0).trail, "");
  const trailing = SAUCER_SHAPES.trail.find((o) => o.id !== "none");
  assert.ok(trailing);
  assert.notEqual(drawSaucer(tileLook(BASE, "trail", trailing.id), "t0", 0).trail, "");
});

test("the comet's gradient id carries the saucer's own id, so two saucers never share one", () => {
  const a = drawSaucer(tileLook(BASE, "trail", "comet"), "ida", 0).trail;
  const b = drawSaucer(tileLook(BASE, "trail", "comet"), "idb", 0).trail;
  assert.match(a, /id="cida"/);
  assert.match(a, /url\(#cida\)/);
  assert.doesNotMatch(a, /idb/);
  assert.match(b, /url\(#cidb\)/);
});
