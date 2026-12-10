// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out. `raster.test-util.ts`
// composites what the fake canvas wrote down, so these read colors as the page would show them.
import { test } from "node:test";
import assert from "node:assert/strict";
import { contrast, rgb } from "../appearance.ts";
import { tokens } from "../css.test-util.ts";
import { artOf, look } from "../theme.ts";
import { restGray } from "./color.ts";
import { fakeCanvas } from "./fake-canvas.test-util.ts";
import { aurora } from "./aurora.ts";
import { CLOSED, EDGE_FADE, TEXT_CLEAR, TEXT_FADE, makeLive, paintMask, pushBeat, stepLive } from "./paint.ts";
import { erased, over, pixelAt } from "./raster.test-util.ts";

const W = 446;
const H = 200;
/** Where a card like the e2e journey's puts its text: STAGE, the title, the owner line, the
 * status, and the stage bar's chip and time. */
const TEXTS = [
  { x: 18, y: 14, w: 44, h: 14 },
  { x: 150, y: 66, w: 120, h: 26 },
  { x: 150, y: 98, w: 60, h: 16 },
  { x: 340, y: 64, w: 60, h: 16 },
  { x: 18, y: 178, w: 62, h: 16 },
  { x: 110, y: 178, w: 30, h: 16 },
];

const CARD = { x: 0, y: 0, w: W, h: H };
const G = 16;
/** The card and the gutter around it, as the room page gives the back canvas at 720 px and wider. */
const VIEW = { x: -G, y: -G, w: W + 2 * G, h: H + 2 * G };

function maskOf(texts, view = CARD, open = CLOSED) {
  const rec = fakeCanvas();
  paintMask(rec.ctx, view, open, texts);
  return (x, y) => pixelAt(rec, x, y)[3];
}

test("the mask erases each line of text and its margin, fades back over TEXT_FADE and leaves the rest", () => {
  const box = { x: 200, y: 80, w: 60, h: 20 };
  const erase = maskOf([box]);
  for (const [x, y] of [[200, 80], [230, 90], [259.5, 99.5], [200 - TEXT_CLEAR, 90], [230, 100 + TEXT_CLEAR - 0.5]]) assert.equal(erase(x, y), 1, `${x},${y}`);
  const half = erase(200 - TEXT_CLEAR - TEXT_FADE / 2, 90);
  assert.ok(half > 0.4 && half < 0.6, `halfway out it erases ${half}`);
  const corner = erase(200 - TEXT_CLEAR - TEXT_FADE * 0.75, 80 - TEXT_CLEAR - TEXT_FADE * 0.75);
  assert.equal(corner, 0, "past the fade's radius off a corner, nothing");
  for (const [x, y] of [[200 - TEXT_CLEAR - TEXT_FADE - 1, 90], [230, 100 + TEXT_CLEAR + TEXT_FADE + 1], [120, 100]]) assert.equal(erase(x, y), 0, `${x},${y}`);
});

test("the mask fades the canvas's edges out over EDGE_FADE", () => {
  const erase = maskOf([]);
  assert.ok(erase(0.5, H / 2) > 0.98, "the outermost pixel all but goes");
  assert.ok(erase(W - 0.5, H / 2) > 0.98);
  assert.ok(erase(W / 2, 0.5) > 0.98);
  assert.ok(erase(W / 2, H - 0.5) > 0.98);
  assert.equal(erase(EDGE_FADE, H / 2), 0);
  assert.equal(erase(W / 2, H / 2), 0);
});

test("a canvas that reaches into the gutter fades at its own edge, not at the card's", () => {
  const erase = maskOf([], VIEW);
  assert.ok(erase(-G + 0.5, H / 2) > 0.98, "the canvas's outermost pixel all but goes");
  assert.ok(erase(W / 2, -G + 0.5) > 0.98);
  assert.ok(erase(W / 2, H + G - 0.5) > 0.98);
  assert.equal(erase(-G + EDGE_FADE, H / 2), 0, "the fade ends EDGE_FADE in from the canvas's edge");
  assert.ok(erase(0.5, H / 2) < 0.6, "the card's own edge is halfway through the fade, no line");
});

test("a side on the window's edge has no fade: the picture runs off the window there", () => {
  const erase = maskOf([], VIEW, { left: true, right: true });
  for (const y of [-G + EDGE_FADE, H / 2, H + G - EDGE_FADE - 0.5]) {
    assert.equal(erase(-G + 0.5, y), 0, `left at ${y}`);
    assert.equal(erase(W + G - 0.5, y), 0, `right at ${y}`);
  }
  assert.ok(erase(W / 2, -G + 0.5) > 0.98, "the top still fades: the ground goes on above it");
  assert.ok(erase(W / 2, H + G - 0.5) > 0.98, "and the bottom");
  const half = maskOf([], VIEW, { left: true, right: false });
  assert.equal(half(-G + 0.5, H / 2), 0);
  assert.ok(half(W + G - 0.5, H / 2) > 0.98, "a side is open by itself");
});

/** A small seeded generator (mulberry32), so a failure names a cover that can be built again. */
function seeded(s) {
  return () => {
    s = (s + 0x6d2b79f5) | 0;
    let t = Math.imul(s ^ (s >>> 15), 1 | s);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
/** The looks the room takes: the default ground, and covers of random pixels and of one color. */
function* looks() {
  for (const theme of ["dark", "light"]) {
    const base = tokens(theme, "violet");
    yield { at: `default ${theme}`, theme, t: { ...base, "--mood-1": base["--accent"], "--mood-2": base["--cyan"], ...look(null, theme).tokens }, ground: look(null, theme).ground };
    for (let i = 0; i < 8; i++) {
      const r = seeded(i + 1);
      const px = Array.from({ length: 64 }, () => [r() * 255, r() * 255, r() * 255, 255].map(Math.round)).flat();
      const l = look(artOf(px), theme);
      yield { at: `cover #${i} ${theme}`, theme, t: { ...base, ...l.tokens }, ground: l.ground };
    }
    const flat = look(artOf(Array.from({ length: 64 }, () => [200, 40, 40, 255]).flat()), theme);
    yield { at: `red cover ${theme}`, theme, t: { ...base, ...flat.tokens }, ground: flat.ground };
  }
}

test("the Aurora at full levels on a beat keeps the card's text at 4.5:1 on every ground, in both themes", () => {
  const erase = maskOf(TEXTS);
  for (const { at, theme, t, ground } of looks()) {
    const dark = theme === "dark";
    const colors = { c1: rgb(t["--mood-1"]), c2: rgb(t["--mood-2"]), gray: restGray(rgb(t["--border"]), dark), dark };
    const g = { w: W, h: H, view: CARD, pad: 18, hasCover: false, coverX: 18, coverY: 100, coverS: 0, cx: 18, cy: 100, rowY: 44, rowH: 112, limit: 178, colors };
    const live = makeLive();
    for (let f = 0; f < 30; f++) stepLive(live, Array(7).fill(1), 1 / 60, 10 + f / 60);
    pushBeat(live, 10.5, 1);
    live.sounding = true;
    const rec = fakeCanvas();
    aurora().draw(rec.ctx, fakeCanvas().ctx, g, live);
    const grounds = [ground.base, ...ground.fields.map((f) => f.color)];
    for (const b of TEXTS) {
      for (const x of [b.x, b.x + b.w / 2, b.x + b.w - 0.5]) {
        for (const y of [b.y, b.y + b.h / 2, b.y + b.h - 0.5]) {
          const px = erased(pixelAt(rec, x, y), erase(x, y));
          for (const gr of grounds) {
            for (const k of ["--text", "--muted", "--green-text", "--accent-text"]) {
              const r = contrast(rgb(t[k]), over(px, gr));
              assert.ok(r >= 4.5, `${at}: ${k} at ${x},${y} on ${gr}: ${r.toFixed(2)}`);
            }
          }
        }
      }
    }
  }
});

test("the Aurora's light ends in its own curve: nothing at the canvas's top and bottom, and no step at the card's edge", () => {
  const colors = { c1: [139, 92, 246], c2: [34, 211, 238], gray: [58, 66, 80], dark: true };
  const g = { w: W, h: H, view: VIEW, pad: 18, hasCover: true, coverX: 26, coverY: 44, coverS: 112, cx: 82, cy: 100, rowY: 44, rowH: 112, limit: 178, colors };
  const live = makeLive();
  for (let f = 0; f < 30; f++) stepLive(live, Array(7).fill(1), 1 / 60, 10 + f / 60);
  pushBeat(live, 10.5, 1);
  live.sounding = true;
  const rec = fakeCanvas();
  aurora().draw(rec.ctx, fakeCanvas().ctx, g, live);
  const alpha = (x, y) => pixelAt(rec, x, y)[3];
  let lit = 0;
  for (let x = -G + 0.5; x < W + G; x += 8) {
    assert.ok(alpha(x, -G + 0.5) < 0.02, `top row at ${x}: ${alpha(x, -G + 0.5).toFixed(3)}`);
    assert.ok(alpha(x, H + G - 0.5) < 0.02, `bottom row at ${x}: ${alpha(x, H + G - 0.5).toFixed(3)}`);
    for (const edge of [0, H]) {
      const step = Math.abs(alpha(x, edge - 0.5) - alpha(x, edge + 0.5));
      assert.ok(step < 0.02, `a step of ${step.toFixed(3)} at ${x},${edge}`);
    }
    lit = Math.max(lit, alpha(x, H / 2));
  }
  assert.ok(lit > 0.3, `the middle of the card is lit: ${lit.toFixed(2)}`);
});
