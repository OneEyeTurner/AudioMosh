// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { fakeCanvas } from "./fake-canvas.test-util.ts";
import { BANDS, STILL_BANDS, PAD, bandAt, beatEnv, closedPath, geometryOf, makeLive, pushBeat, rng, smoothstep, squircleR, stepLive, stillLive } from "./paint.ts";

test("a band curve passes through each band and eases between neighbors", () => {
  const lv = [0, 1, 0, 0, 0, 0, 0.5];
  for (let i = 0; i < BANDS; i++) assert.equal(bandAt(lv, i / (BANDS - 1)), lv[i], `band ${i}`);
  assert.ok(Math.abs(bandAt(lv, 1 / 12) - 0.5) < 1e-9, "halfway between two bands");
  assert.equal(bandAt(lv, -3), lv[0]);
  assert.equal(bandAt(lv, 9), lv[6]);
});

test("a squircle is a circle at 2 and squarer above it", () => {
  for (const th of [0, 0.4, 1, 2.5, 4]) assert.ok(Math.abs(squircleR(th, 60, 2) - 60) < 1e-9, `circle at ${th}`);
  assert.ok(Math.abs(squircleR(0, 60, 5) - 60) < 1e-9, "its edges are at the radius");
  const corner = squircleR(Math.PI / 4, 60, 5);
  assert.ok(corner > 60 && corner < 60 * Math.SQRT2, `its corner at ${corner} lies between circle and square`);
  assert.ok(squircleR(Math.PI / 4, 60, 8) > corner, "a higher power is squarer");
});

test("smoothstep eases from 0 to 1 and runs backward when the edges swap", () => {
  assert.equal(smoothstep(0, 10, -5), 0);
  assert.equal(smoothstep(0, 10, 15), 1);
  assert.equal(smoothstep(0, 10, 5), 0.5);
  assert.ok(Math.abs(smoothstep(10, 0, 2) - (1 - smoothstep(0, 10, 2))) < 1e-9);
});

test("a closed curve starts at its first point and ends each segment on the next point", () => {
  const xy = [0, 0, 10, 0, 10, 10, 0, 10];
  const rec = fakeCanvas();
  closedPath(rec.ctx, xy, 4);
  const [begin, move, ...rest] = rec.calls;
  assert.equal(begin.op, "beginPath");
  assert.deepEqual(move.args, [0, 0]);
  const curves = rest.filter((c) => c.op === "bezierCurveTo");
  assert.equal(curves.length, 4);
  curves.forEach((c, i) => assert.deepEqual(c.args.slice(4), [xy[((i + 1) % 4) * 2], xy[((i + 1) % 4) * 2 + 1]], `segment ${i}`));
  assert.equal(rest.at(-1).op, "closePath");
});

test("the seeded generator repeats and stays between 0 and 1", () => {
  const a = rng(5);
  const b = rng(5);
  for (let i = 0; i < 100; i++) {
    const v = a();
    assert.equal(v, b());
    assert.ok(v >= 0 && v < 1);
  }
  assert.notEqual(rng(5)(), rng(6)());
});

test("the bands follow a loud frame in about 45 ms and fall back to exact silence", () => {
  const L = makeLive();
  const loud = Array(BANDS).fill(1);
  stepLive(L, loud, 0.033, 1);
  assert.ok(L.lv[0] > 0.45 && L.lv[0] < 0.55, `one frame moves it about halfway, to ${L.lv[0]}`);
  for (let t = 2; t < 12; t++) stepLive(L, loud, 0.033, t);
  assert.ok(L.lv[0] > 0.99);
  assert.ok(Math.abs(L.loud - 1) < 0.01 && Math.abs(L.bass - 1) < 0.01);
  let sounds = true;
  let steps = 0;
  while (sounds && steps++ < 1000) sounds = stepLive(L, null, 0.016, 20 + steps);
  assert.equal(sounds, false, "the levels settle");
  assert.ok(steps * 0.016 < 0.6, `in ${steps * 0.016} s`);
  assert.deepEqual([...L.lv], Array(BANDS).fill(0));
});

test("bass, mids, treble and loudness read the bands as the prototype groups them", () => {
  const L = makeLive();
  L.lv.set([0.2, 0.6, 0.3, 0.3, 0.6, 0.4, 0.8]);
  stepLive(L, [0.2, 0.6, 0.3, 0.3, 0.6, 0.4, 0.8], 100, 1);
  assert.ok(Math.abs(L.bass - 0.54) < 1e-6, "bass is the louder of band 0 and 0.9 of band 1");
  assert.ok(Math.abs(L.mid - 0.4) < 1e-6);
  assert.ok(Math.abs(L.high - 0.6) < 1e-6);
});

test("the still frame is the calm hill with no beats, whatever came before", () => {
  const L = makeLive();
  stepLive(L, Array(BANDS).fill(1), 1, 5);
  pushBeat(L, 5, 1);
  stillLive(L);
  assert.deepEqual([...L.lv].map((v) => +v.toFixed(2)), [...STILL_BANDS]);
  assert.equal(L.beats.length, 0);
  assert.equal(L.still, true);
  assert.ok(Math.abs(L.bass - STILL_BANDS[0]) < 1e-6, "bass is the first band of the hill");
});

test("a beat's envelope starts at its strength and decays, and a stale beat is dropped", () => {
  const L = makeLive();
  assert.equal(beatEnv(L, 0.2), 0, "no beat, no envelope");
  L.t = 10;
  pushBeat(L, 10, 0.8);
  assert.equal(beatEnv(L, 0.2), 0.8);
  L.t = 10.2;
  assert.ok(Math.abs(beatEnv(L, 0.2) - 0.8 / Math.E) < 1e-9);
  L.t = 30;
  pushBeat(L, 30, 0.5);
  assert.equal(L.beats.length, 1, "the beat from 20 s ago is gone");
  for (let i = 0; i < 100; i++) pushBeat(L, 30 + i / 1000, 0.5);
  assert.ok(L.beats.length <= 40, "only the newest few are kept");
});

test("the geometry reads the cover's centre and side though a thump has grown it", () => {
  const row = { x: 18, y: 44, w: 410, h: 112 };
  const calm = geometryOf({ w: 446, h: 200 }, row, { x: 26, y: 44, w: 112, h: 112 }, { scale: 1, hasCover: true, marginBelow: 10, gap: 12 });
  assert.deepEqual([calm.coverX, calm.coverY, calm.coverS, calm.cx, calm.cy], [26, 44, 112, 82, 100]);
  // The same cover while it is 3% bigger around the same centre.
  const s = 1.03;
  const side = 112 * s;
  const grown = geometryOf({ w: 446, h: 200 }, row, { x: 82 - side / 2, y: 100 - side / 2, w: side, h: side }, { scale: s, hasCover: true, marginBelow: 10, gap: 12 });
  for (const k of ["coverX", "coverY", "coverS", "cx", "cy"]) assert.ok(Math.abs(grown[k] - calm[k]) < 1e-9, k);
  assert.equal(calm.limit, 44 + 112 + 10 + 12, "nothing draws below the row's margin and the card's gap");
  assert.equal(calm.hasCover, true);
});

test("the geometry's view is the back canvas's box, and the card's own when the canvas has no gutter", () => {
  const row = { x: 18, y: 44, w: 410, h: 112 };
  const o = { scale: 1, hasCover: true, marginBelow: 10, gap: 12 };
  assert.deepEqual(geometryOf({ w: 446, h: 200 }, row, null, o).view, { x: 0, y: 0, w: 446, h: 200 });
  const view = { x: -16, y: -16, w: 478, h: 232 };
  const g = geometryOf({ w: 446, h: 200 }, row, null, { ...o, view });
  assert.deepEqual(g.view, view);
  assert.deepEqual([g.w, g.h, g.limit], [446, 200, 178], "the card's own measures do not move with the gutter");
});

test("with no cover element the geometry sits at the card's left padding", () => {
  const g = geometryOf({ w: 446, h: 150 }, { x: 18, y: 44, w: 410, h: 100 }, null, { scale: 1, hasCover: true, marginBelow: 0, gap: 12 });
  assert.deepEqual([g.coverS, g.cx, g.cy, g.hasCover], [0, PAD, 94, false]);
  const disc = geometryOf({ w: 446, h: 150 }, { x: 18, y: 44, w: 410, h: 112 }, { x: 26, y: 44, w: 112, h: 112 }, { scale: 1, hasCover: false, marginBelow: 10, gap: 12 });
  assert.equal(disc.hasCover, false, "the placeholder disc is round, not a cover");
  assert.equal(disc.coverS, 112);
});
