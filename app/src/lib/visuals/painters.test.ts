// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out. A fake canvas writes
// down what each painter draws, so the tests read its frames without a browser.
import { test } from "node:test";
import assert from "node:assert/strict";
import { VISUALS } from "../visuals.ts";
import { fakeCanvas } from "./fake-canvas.test-util.ts";
import { painterFor } from "./index.ts";
import { BANDS, makeLive, pushBeat, stepLive, stillLive } from "./paint.ts";

const DT = 1 / 60;
const THEMES = [true, false];
const colors = (dark) => ({ c1: [139, 92, 246], c2: [34, 211, 238], gray: dark ? [58, 66, 80] : [196, 202, 214], dark });
const scene = (dark, over = {}) => ({ w: 446, h: 200, view: { x: 0, y: 0, w: over.w ?? 446, h: over.h ?? 200 }, pad: 18, hasCover: true, coverX: 26, coverY: 44, coverS: 112, cx: 82, cy: 100, rowY: 44, rowH: 112, limit: 178, colors: colors(dark), ...over });
const LOUD = [0.9, 0.8, 0.6, 0.5, 0.4, 0.3, 0.2];

/** A card with a painter on it: `frame` draws one more frame of what the page would feed it. */
function card(visual, dark = true, over = {}) {
  const painter = painterFor(visual);
  const live = makeLive();
  const back = fakeCanvas();
  const front = fakeCanvas();
  const g = scene(dark, over);
  let t = 100;
  return {
    painter, live, back, front,
    /** One frame at 60 per second. `bands` null is silence. */
    frame({ bands = null, sounding = true, beat = 0, dt = DT } = {}) {
      t += dt;
      stepLive(live, bands, dt, t);
      live.sounding = sounding;
      if (beat) pushBeat(live, t, beat);
      back.clear();
      front.clear();
      return painter.draw(back.ctx, front.ctx, g, live);
    },
    still() {
      stillLive(live);
      live.sounding = true;
      back.clear();
      front.clear();
      return painter.draw(back.ctx, front.ctx, g, live);
    },
  };
}

test("every visual draws only real numbers, playing, on a beat, at rest and still, in both themes", () => {
  for (const visual of VISUALS) {
    for (const dark of THEMES) {
      const c = card(visual, dark);
      const seen = [];
      for (let i = 0; i < 90; i++) {
        c.frame({ bands: LOUD, beat: i % 20 === 0 ? 0.8 : 0 });
        seen.push(...c.back.numbers(), ...c.front.numbers());
      }
      for (let i = 0; i < 60; i++) {
        c.frame({ sounding: false });
        seen.push(...c.back.numbers());
      }
      c.still();
      seen.push(...c.back.numbers());
      assert.ok(seen.length > 1000, `${visual} drew`);
      assert.ok(seen.every(Number.isFinite), `${visual} ${dark ? "dark" : "light"} drew a number that is not one`);
    }
  }
});

test("a still frame is the same every time it is drawn, and on a new painter", () => {
  for (const visual of VISUALS) {
    const a = card(visual);
    a.still();
    const first = a.back.log();
    assert.ok(first.length > 200, visual);
    a.still();
    assert.equal(a.back.log(), first, `${visual} drawn again`);
    const b = card(visual);
    b.still();
    assert.equal(b.back.log(), first, `${visual} on a new painter`);
  }
});

test("a still frame is nothing that moves", () => {
  for (const visual of VISUALS) assert.equal(card(visual).still(), false, visual);
});

test("while music plays no frame is like the one before it", () => {
  for (const visual of VISUALS) {
    const c = card(visual);
    for (let i = 0; i < 30; i++) c.frame({ bands: LOUD });
    const before = c.back.log();
    assert.equal(c.frame({ bands: LOUD }), true, `${visual} says it still moves`);
    assert.notEqual(c.back.log(), before, visual);
  }
});

test("when the song stops every visual comes to rest within seconds, and the rest frame holds", () => {
  for (const visual of VISUALS) {
    const c = card(visual);
    for (let i = 0; i < 180; i++) c.frame({ bands: LOUD, beat: i % 25 === 0 ? 1 : 0 });
    let frames = 0;
    while (c.frame({ sounding: false }) && frames++ < 60 * 12);
    assert.ok(frames < 60 * 9, `${visual} was still moving after ${frames / 60} s`);
    c.frame({ sounding: false });
    const rest = c.back.log();
    for (let i = 0; i < 5; i++) {
      assert.equal(c.frame({ sounding: false }), false, visual);
      assert.equal(c.back.log(), rest, `${visual}: the rest frame changed`);
    }
    // A redraw with no time passing, as a resize asks for, shows the same picture.
    c.frame({ sounding: false, dt: 0 });
    assert.equal(c.back.log(), rest, `${visual}: a redraw changed the rest frame`);
  }
});

test("a paused stage rests on a frame that is neither the playing one nor blank", () => {
  for (const visual of VISUALS) {
    const c = card(visual);
    for (let i = 0; i < 60; i++) c.frame({ bands: LOUD });
    const playing = c.back.log();
    for (let i = 0; i < 60 * 9; i++) c.frame({ sounding: false });
    assert.notEqual(c.back.log(), playing, visual);
    assert.ok(c.back.calls.some((x) => x.op === "fill" || x.op === "stroke" || x.op === "fillRect"), `${visual} drew nothing at rest`);
  }
});

test("a paused stage rests in gray: nothing on either canvas has the cover's colors", () => {
  // The grays are a little blue (a chroma of 22 and 18); the mood colors here have 154 and 204.
  const chroma = (text) => {
    const m = /rgba?\((\d+),\s*(\d+),\s*(\d+)/.exec(text);
    return m ? Math.max(+m[1], +m[2], +m[3]) - Math.min(+m[1], +m[2], +m[3]) : 0;
  };
  for (const dark of THEMES) {
    for (const visual of VISUALS) {
      const c = card(visual, dark);
      for (let i = 0; i < 60; i++) c.frame({ bands: LOUD, beat: i === 30 ? 1 : 0 });
      for (let i = 0; i < 60 * 9; i++) c.frame({ sounding: false });
      for (const rec of [c.back, c.front]) {
        for (const x of rec.calls) {
          const color = x.op === "addColorStop" ? x.args[1] : x.op === "set fillStyle" || x.op === "set strokeStyle" ? x.args[0] : null;
          if (typeof color === "string") assert.ok(chroma(color) <= 25, `${visual} (${dark ? "dark" : "light"}) drew ${color} at rest`);
        }
      }
    }
  }
});

test("nothing but the aurora draws below the row, where the stage bar's line begins", () => {
  for (const visual of VISUALS) {
    const c = card(visual);
    c.frame({ bands: LOUD });
    const clips = c.back.calls.map((x, i) => (x.op === "clip" ? c.back.calls[i - 1] : null)).filter(Boolean);
    const limited = clips.filter((r) => r.op === "rect" && r.args[1] === 0 && r.args[3] === 178);
    if (visual === "aurora") assert.equal(clips.length, 0, "the aurora lights the whole card");
    else assert.ok(limited.length >= 1, `${visual} drew with no limit at the stage bar`);
  }
});

test("a visual draws on into the gutter around the card, and still stops at the stage bar", () => {
  const view = { x: -16, y: -16, w: 446 + 32, h: 200 + 32 };
  for (const visual of VISUALS) {
    if (visual === "aurora") continue;
    const c = card(visual, true, { view });
    c.frame({ bands: LOUD });
    const clips = c.back.calls.map((x, i) => (x.op === "clip" ? c.back.calls[i - 1] : null)).filter(Boolean);
    const whole = clips.filter((r) => r.op === "rect" && r.args[0] === -16 && r.args[1] === -16 && r.args[2] === 478 && r.args[1] + r.args[3] === 178);
    assert.ok(whole.length >= 1, `${visual} clips to ${JSON.stringify(clips.map((r) => r.args))}: the card's box, not the canvas's`);
  }
});

test("the ribbons and the river run to the canvas's right edge, past the card's", () => {
  const view = { x: -16, y: -16, w: 446 + 32, h: 200 + 32 };
  for (const visual of ["ribbons", "river", "haloRibbons"]) {
    const reach = (over) => {
      const c = card(visual, true, over);
      c.still();
      return Math.max(...c.back.calls.filter((x) => x.op === "lineTo").map((x) => x.args[0]));
    };
    assert.ok(reach({ view }) >= 446 + 16 - 4, `${visual} ends at ${reach({ view })}, short of the canvas's edge at 462`);
    assert.ok(reach({}) < 446 + 16 - 4, `${visual} on a canvas the card's size ends at ${reach({})}`);
  }
});

test("only the moons draw in front of the cover", () => {
  for (const visual of VISUALS) {
    const c = card(visual);
    for (let i = 0; i < 30; i++) c.frame({ bands: LOUD });
    const drawn = c.front.calls.filter((x) => !["save", "restore"].includes(x.op));
    if (visual === "moons") assert.ok(drawn.some((x) => x.op === "arc" || x.op === "stroke"), "the moons pass in front");
    else assert.equal(drawn.length, 0, visual);
  }
});

test("the front canvas only ever takes color inside the cover's box", () => {
  const c = card("moons");
  for (let i = 0; i < 30; i++) c.frame({ bands: LOUD });
  const at = c.front.calls.findIndex((x) => x.op === "clip");
  assert.ok(at > 0, "the moons clip the front canvas");
  const rect = c.front.calls[at - 1];
  const g = scene(true);
  assert.ok(["roundRect", "rect"].includes(rect.op));
  assert.deepEqual(rect.args.slice(0, 4), [g.coverX - 2, g.coverY - 2, g.coverS + 4, g.coverS + 4]);
  assert.ok(c.front.calls.indexOf(c.front.calls.find((x) => x.op === "arc")) > at, "it clips before it draws");
});

test("the cover grows on a beat in the halo, and falls back as the beat fades", () => {
  for (const visual of ["halo", "haloRibbons"]) {
    const c = card(visual);
    for (let i = 0; i < 30; i++) c.frame({ bands: LOUD });
    assert.ok(Math.abs(c.painter.thump - 1) < 1e-9, `${visual} rests at 1`);
    c.frame({ bands: LOUD, beat: 1 });
    assert.ok(c.painter.thump > 1.025 && c.painter.thump <= 1.03 + 1e-9, `${visual} grew to ${c.painter.thump}`);
    for (let i = 0; i < 120; i++) c.frame({ bands: LOUD });
    assert.ok(c.painter.thump < 1.001, `${visual} fell back`);
    c.still();
    assert.equal(c.painter.thump, 1, `${visual} holds the cover still under reduced motion`);
  }
  for (const visual of VISUALS.filter((v) => !v.includes("alo"))) {
    const c = card(visual);
    c.frame({ bands: LOUD, beat: 1 });
    assert.equal(c.painter.thump, 1, `${visual} leaves the cover alone`);
  }
});

test("a beat throws sparks off the cover", () => {
  const c = card("sparks");
  for (let i = 0; i < 20; i++) c.frame({ bands: [0.3, 0.3, 0.2, 0.2, 0.2, 0.1, 0.1] });
  const dots = () => c.back.calls.filter((x) => x.op === "arc").length;
  const quiet = dots();
  c.frame({ bands: LOUD, beat: 1 });
  assert.ok(dots() > quiet + 100, `${dots()} dots after a beat against ${quiet} before`);
});

test("sparks never outnumber their pool, however many beats come", () => {
  const c = card("sparks");
  for (let i = 0; i < 400; i++) c.frame({ bands: LOUD, beat: 1 });
  assert.ok(c.back.calls.filter((x) => x.op === "arc").length <= 800);
});

test("the river takes about six seconds to flow flat after the song stops", () => {
  const c = card("river");
  for (let i = 0; i < 300; i++) c.frame({ bands: LOUD });
  let frames = 0;
  while (c.frame({ sounding: false }) && frames++ < 60 * 12);
  assert.ok(frames / 60 > 4 && frames / 60 < 8, `flat after ${frames / 60} s`);
});

test("the river lays its colors over each other, in both themes, as the signed-off picture does", () => {
  for (const dark of THEMES) {
    const c = card("river", dark);
    for (let i = 0; i < 30; i++) c.frame({ bands: LOUD });
    const modes = c.back.calls.filter((x) => x.op === "set globalCompositeOperation").map((x) => x.args[0]);
    assert.ok(!modes.includes("lighter"), `the ${dark ? "dark" : "light"} river added light`);
  }
});

test("a narrow card and a wide one both draw", () => {
  for (const visual of VISUALS) {
    for (const w of [346, 446, 608, 900]) {
      const c = card(visual, true, { w, limit: 178 });
      for (let i = 0; i < 20; i++) c.frame({ bands: LOUD, beat: i === 3 ? 1 : 0 });
      assert.ok(c.back.numbers().every(Number.isFinite), `${visual} at ${w}`);
    }
  }
});

test("a card with no cover element draws from the left padding", () => {
  for (const visual of VISUALS) {
    const c = card(visual, true, { hasCover: false, coverS: 0, coverX: 18, cx: 18, cy: 100 });
    for (let i = 0; i < 20; i++) c.frame({ bands: LOUD, beat: i === 3 ? 1 : 0 });
    assert.ok(c.back.numbers().every(Number.isFinite), visual);
  }
});

test("seven bands is what every painter reads", () => {
  assert.equal(BANDS, 7);
});

test("the Sparks' still scatter moves with the cover when the card is laid out again", () => {
  const sparksAt = (over) => {
    const painter = painterFor("sparks");
    const live = makeLive();
    stillLive(live);
    live.sounding = true;
    const rec = fakeCanvas();
    const draw = (o) => {
      rec.clear();
      painter.draw(rec.ctx, fakeCanvas().ctx, scene(true, o), live);
      return rec.calls.filter((x) => x.op === "arc").map((x) => x.args.slice(0, 2));
    };
    return { first: draw({}), moved: draw(over), back: draw({}) };
  };
  const { first, moved, back } = sparksAt({ cx: 182, cy: 120, coverX: 126, coverY: 64 });
  assert.ok(first.length > 40, `${first.length} arcs`);
  assert.equal(moved.length, first.length);
  moved.forEach(([x, y], i) => {
    assert.ok(Math.abs(x - first[i][0] - 100) < 1e-9 && Math.abs(y - first[i][1] - 20) < 1e-9, `spark ${i} at ${x},${y}, from ${first[i]}`);
  });
  assert.deepEqual(back, first, "laid out as before, the same scatter");
});
