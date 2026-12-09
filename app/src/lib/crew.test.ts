import { test } from "node:test";
import assert from "node:assert/strict";
import { crewLine, quietNote } from "./crew.ts";

const Q = 255;
const ada = { idx: 0, name: "Ada", sources: [{ id: 0, label: "Cider" }] };
const bo = { idx: 1, name: "Bo", sources: [] };
const cy = { idx: 2, name: "Cy", sources: [{ id: 0, label: "Firefox" }, { id: 1, label: "mpv" }, { id: Q, label: "Queue" }] };
const di = { idx: 3, name: "Di", sources: [] };
const queue = [{ owner: 0 }, { owner: 2 }, { owner: 0 }, { owner: 2 }, { owner: 2 }];

test("a member's line says what they share and how many songs they queued", () => {
  assert.equal(crewLine(ada, queue), "Sharing Cider · 2 queued");
  assert.equal(crewLine(cy, queue), "Sharing Firefox and mpv · 3 queued", "a queue that plays is not a share");
  assert.equal(crewLine(ada, []), "Sharing Cider");
  assert.equal(crewLine(bo, [{ owner: 1 }]), "1 queued");
  assert.equal(crewLine(bo, queue), "Not sharing");
});

test("the quiet note names the friends with nothing to play, never you", () => {
  assert.equal(quietNote([ada, bo, cy], queue, 0), "Bo has nothing to play, so they have no row in Ready to play.");
  assert.equal(quietNote([ada, bo, cy, di], queue, 0), "Bo and Di have nothing to play, so they have no rows in Ready to play.");
  assert.equal(quietNote([ada, bo, cy, di, { idx: 4, name: "Eve", sources: [] }], queue, 0), "Bo, Di and Eve have nothing to play, so they have no rows in Ready to play.");
  assert.equal(quietNote([ada, bo], queue, 1), null, "you know you have nothing to play");
  assert.equal(quietNote([ada, bo], [{ owner: 1 }], 0), null, "a queued song is something to play");
});
