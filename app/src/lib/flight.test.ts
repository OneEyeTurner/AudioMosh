// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  CALM_OF, FAR, PAD, PATTERNS, RUSH, advance, assign, covers, crashes, footprint, newCraft, newWorld, openBox, openRound, openSky, orderFor, park, parking, part,
  patternById, rushes, scaleFor, sizeWorld, skyMotion, step, stow, touching, within,
} from "./flight.ts";
import { makeRoll } from "./roll.ts";

const roll = makeRoll("party-7f3a|Tone Loop 122 · play 1");

/** A room as the page measures it: the window, three cards over its body, a header and a status bar, and n saucers. */
function room({ n, w = 1280, h = 860, pattern = "drift", name = (i) => 70 + (i % 5) * 14, lovers = [], keep = [] }) {
  const bounds = { x: 0, y: 0, w, h };
  const world = newWorld(roll, bounds);
  const narrow = w < 900;
  const cards = narrow ? [{ x: 12, y: 120, w: w - 24, h: 260 }, { x: 12, y: 396, w: w - 24, h: 200 }] : [
    { x: 16, y: 80, w: 280, h: 420 }, { x: 312, y: 80, w: w - 312 - 326, h: 300 }, { x: w - 310, y: 80, w: 294, h: 240 },
  ];
  world.panels = [{ x: 0, y: 0, w, h: 56 }, ...cards, { x: 0, y: h - 36, w, h: 36 }];
  world.body = { x: 0, y: 56, w, h: h - 92 };
  world.keep = keep;
  const crafts = Array.from({ length: n }, (_, i) => newCraft(i, w / 2 + (i - n / 2) * 25, -40 - (i % 3) * 20));
  sizeWorld(world, crafts, (c) => name(c.idx));
  world.sky = openSky(bounds, world.panels, 50 * scaleFor(n));
  world.form.pattern = patternById(pattern);
  world.form.lovers = new Set(lovers);
  return { world, crafts };
}

/** Flies the room for `seconds` at 60 frames a second with a 120 BPM beat, calling `each(now)` after every frame. */
function fly({ world, crafts }, seconds, each, { mood = "loud", from = 0 } = {}) {
  const dt = 1 / 60;
  let lastBeat = -1;
  for (let f = 0; f < seconds * 60; f++) {
    const now = from + f * dt * 1000, bt = now / 500;
    Object.assign(world.form, { bt, bar: Math.floor(bt / 4), section: Math.floor(bt / 32), energy: mood === "quiet" ? 0.1 : 0.3, kick: Math.max(0, 1 - (bt % 1) * 4), beatMs: 500 });
    if (Math.floor(bt) !== lastBeat) {
      lastBeat = Math.floor(bt);
      world.form.pattern.beat?.({ n: lastBeat, key: lastBeat, now, crafts, mood, roll });
    }
    step(crafts, dt, now, world);
    crashes(crafts, now);
    each?.(now);
  }
}

const together = (a, c, now) =>
  (a.rush && a.rush.to === c) || (c.rush && c.rush.to === a) ||
  (now - a.crashAt < 340 && a.crashWith === c) || (now - c.crashAt < 340 && c.crashWith === a);

/** How many frames had two saucers' art and tags (padding aside, and a pixel of slack) touching, outside a rush and a crash. */
function overlaps(r, seconds, opts) {
  let frames = 0, worst = 0;
  fly(r, 8, null, opts);
  fly(r, seconds, (now) => {
    let bad = false;
    for (let i = 0; i < r.crafts.length; i++) for (let j = i + 1; j < r.crafts.length; j++) {
      const a = r.crafts[i], c = r.crafts[j];
      if (!touching(a, c, 2 * PAD + 1) || together(a, c, now)) continue;
      bad = true;
      worst = Math.max(worst, Math.min(a.foot.hw + c.foot.hw - Math.abs(c.x - a.x), a.foot.hh + c.foot.hh - Math.abs(c.y - a.y)));
    }
    if (bad) frames++;
  }, { ...opts, from: 8000 });
  return { frames, worst };
}

test("a footprint holds the art and the name tag with 5 px of padding", () => {
  const f = footprint(0.58, 0);
  assert.equal(f.hw, 54 * 0.58 + PAD);
  assert.equal(f.top, -20 - 26 * 0.58);
  assert.equal(f.bottom, 22 + 50 * 0.58);
  assert.equal(f.hh, (f.bottom - f.top) / 2 + PAD);
  assert.equal(footprint(0.58, 200).hw, 100 + PAD, "a long name makes it wider");
  assert.deepEqual([6, 7, 10, 11, 16].map(scaleFor), [0.8, 0.68, 0.68, 0.58, 0.58]);
});

test("there are seven swarm patterns, each with an id, a name, an emote and odds", () => {
  assert.deepEqual(PATTERNS.map((p) => p.id), ["drift", "wave", "fans", "mosh", "orbit", "conga", "flock"]);
  for (const p of PATTERNS) {
    assert.ok(p.name && p.emote && p.what, p.id);
    for (const mood of ["calm", "loud"]) for (const love of [0, 0.4, 1]) assert.ok(p.odds(mood, love) >= 0);
  }
  assert.equal(patternById("fans").odds("calm", 0), 0, "never picked when nobody loves the song");
  assert.equal(patternById("nope"), undefined);
  assert.deepEqual(PATTERNS.filter((p) => p.beat).map((p) => p.id), ["mosh"]);
  assert.deepEqual(["quiet", "loud", "drop"].map((m) => CALM_OF[m]), ["calm", "loud", "loud"]);
});

test("each pattern lays every saucer out inside the room, at any count", () => {
  for (const p of PATTERNS) for (const n of [1, 2, 5, 8, 16]) for (const w of [1280, 420]) {
    const { world, crafts } = room({ n, w, lovers: [1, 3] });
    const f = { b: world.bounds, cx: w / 2, cy: 430, gx: world.gx, gy: world.gy, t: 12.5, bt: 7.3, bar: 1, energy: 0.2, kick: 0.4, lovers: world.form.lovers };
    const at = p.layout(orderFor(crafts, 0, f.lovers, roll), f);
    assert.equal(at.length, n, `${p.id} ${n}`);
    for (const s of at) {
      assert.ok(Number.isFinite(s.x) && Number.isFinite(s.y), `${p.id} ${n}: ${s.x}, ${s.y}`);
      assert.ok(s.x >= -1 && s.x <= w + 1 && s.y >= -1 && s.y <= 860 + 1, `${p.id} ${n} at ${w}: ${s.x}, ${s.y}`);
    }
  }
});

test("a saucer takes the nearest free slot, and a slot with a role goes to a member that has it", () => {
  const crafts = [newCraft(0, 10, 10), newCraft(1, 500, 10), newCraft(2, 250, 400)];
  const at = [{ x: 480, y: 20 }, { x: 260, y: 390 }, { x: 0, y: 0 }];
  assign(crafts, at);
  assert.deepEqual(crafts.map((c) => c.slot), [2, 0, 1]);
  assert.equal(new Set(crafts.map((c) => c.slot)).size, 3, "every slot once");
  // A hub slot goes only to the member the pattern named, wherever the others are.
  const [a, b] = [newCraft(0, 0, 0), newCraft(1, 900, 900)];
  assign([a, b], [{ x: 0, y: 0, g: "edge" }, { x: 900, y: 900, g: "hub" }]);
  assert.deepEqual([a.slot, b.slot], [0, 1], "each in its own group, though b sits on a's slot far away");
  const [c, d] = [newCraft(0, 900, 900), newCraft(1, 0, 0)];
  assign([c, d], [{ x: 0, y: 0, g: "edge" }, { x: 900, y: 900, g: "hub" }]);
  assert.deepEqual([c.slot, d.slot], [0, 1], "the groups are the slots' own: list order gave c the edge slot");
});

test("the order of a section puts lovers first and is the same on every screen", () => {
  const crafts = Array.from({ length: 10 }, (_, i) => newCraft(i));
  const lovers = new Set([7, 2]);
  const one = orderFor(crafts, 3, lovers, makeRoll("r")).map((c) => c.idx);
  const two = orderFor([...crafts].reverse(), 3, lovers, makeRoll("r")).map((c) => c.idx);
  assert.deepEqual(one, two);
  assert.deepEqual(new Set(one.slice(0, 2)), lovers);
  assert.notDeepEqual(one, orderFor(crafts, 4, lovers, makeRoll("r")).map((c) => c.idx), "another section shuffles again");
});

test("two saucers that overlap are parted, and a performer makes the others move", () => {
  const a = newCraft(0, 400, 300), c = newCraft(1, 420, 300);
  part([a, c], 1 / 60, 0);
  assert.ok(!touching(a, c, 2 * PAD), "parted past the padding in one step");
  assert.ok(a.x < 400 && c.x > 420, "each gives way");
  const p = newCraft(0, 400, 300), q = newCraft(1, 440, 300);
  p.role = "perform";
  part([p, q], 1 / 60, 0);
  assert.ok(Math.abs(p.x - 400) < 0.2 * Math.abs(q.x - 440), "the performer is ten times as heavy");
  // A rush may reach its mark, and a crashed pair may touch for 300 ms.
  const r = newCraft(0, 400, 300), s = newCraft(1, 420, 300);
  r.rush = { to: s, until: 1000 };
  part([r, s], 1 / 60, 0);
  assert.deepEqual([r.x, s.x], [400, 420]);
  const x = newCraft(0, 400, 300), y = newCraft(1, 420, 300);
  x.crashAt = y.crashAt = 100; x.crashWith = y; y.crashWith = x;
  part([x, y], 1 / 60, 399);
  assert.deepEqual([x.x, y.x], [400, 420]);
  part([x, y], 1 / 60, 400);
  assert.ok(!touching(x, y, 2 * PAD));
});

test("a rush that reaches its mark is a crash: both bounce off and the rush is over", () => {
  const a = newCraft(0, 400, 300), c = newCraft(1, 430, 300);
  a.rush = { to: c, until: 1000 };
  assert.deepEqual(crashes([a, c], 10).map((p) => p.map((q) => q.idx)), [[0, 1]]);
  assert.equal(a.rush, null);
  assert.ok(a.vx < 0 && c.vx > 0, "they bounce apart");
  assert.equal(a.crashAt, 10);
  assert.equal(c.crashWith, a);
  // A rush still on its way is no crash; one that ran out is dropped.
  const far = newCraft(2, 900, 300), e = newCraft(3, 100, 300);
  e.rush = { to: far, until: 1000 };
  assert.deepEqual(crashes([e, far], 10), []);
  assert.ok(e.rush);
  assert.deepEqual(crashes([e, far], 1001), []);
  assert.equal(e.rush, null);
});

for (const [name, opts] of [
  ["16 saucers in a wide window", { n: 16, w: 1280, h: 860, lovers: [1, 3, 6, 10, 13] }],
  ["16 saucers in a narrow window", { n: 16, w: 420, h: 860, lovers: [1, 3, 6, 10, 13] }],
  ["8 saucers with a control kept clear", { n: 8, w: 1280, h: 860, lovers: [1, 3], keep: [{ x: 500, y: 760, w: 300, h: 40 }] }],
]) {
  for (const p of PATTERNS) {
    test(`no two footprints overlap through a minute of ${p.name}: ${name}`, () => {
      const r = room({ ...opts, pattern: p.id });
      const { frames, worst } = overlaps(r, 60);
      assert.equal(frames, 0, `${frames} frames with a pair overlapping, by up to ${worst.toFixed(1)} px`);
    });
  }
}

test("a calm bar of a mosh pit flies without a rush on most beats and still parts every pair", () => {
  const r = room({ n: 16, pattern: "mosh", lovers: [1, 3, 6] });
  const { frames } = overlaps(r, 40, { mood: "quiet" });
  assert.equal(frames, 0);
});

test("the mosh pit's rush shares come out at 5%, 12% and 30% of beats", () => {
  for (const mood of ["quiet", "loud", "drop"]) {
    const crafts = Array.from({ length: 8 }, (_, i) => newCraft(i));
    let rushed = 0;
    const BEATS = 20_000;
    for (let n = 0; n < BEATS; n++) {
      const before = crafts.map((c) => c.rushBeat);
      rushes({ n, key: n, now: n * 500, crafts, mood, roll });
      crafts.forEach((c, i) => { if (c.rushBeat !== before[i]) rushed++; });
    }
    const share = rushed / (BEATS * crafts.length);
    assert.ok(Math.abs(share - RUSH[mood]) < 0.004, `${mood}: ${(share * 100).toFixed(2)}% of beats, wanted ${RUSH[mood] * 100}%`);
  }
  assert.deepEqual(RUSH, { quiet: 0.05, loud: 0.12, drop: 0.3 });
});

test("a saucer that just rushed sits out the next beat, and who rushes whom is the same on every screen", () => {
  const one = Array.from({ length: 6 }, (_, i) => newCraft(i)), two = Array.from({ length: 6 }, (_, i) => newCraft(i));
  const last = new Map();
  for (let n = 0; n < 3000; n++) {
    rushes({ n, key: n, now: n * 500, crafts: one, mood: "drop", roll });
    rushes({ n, key: n, now: n * 500 + 37, crafts: two, mood: "drop", roll: makeRoll("party-7f3a|Tone Loop 122 · play 1") });
    one.forEach((c, i) => {
      assert.equal(c.rush?.to.idx, two[i].rush?.to.idx);
      assert.equal(c.rushBeat, two[i].rushBeat);
      if (c.rushBeat === n) {
        assert.ok(!(last.get(i) === n - 1), "rushed on two beats running");
        last.set(i, n);
      }
    });
  }
  assert.ok(last.size === 6);
  // The away, the performer and the crew do not rush, and nobody rushes alone.
  const crowd = [newCraft(0), newCraft(1), newCraft(2), newCraft(3)];
  crowd[0].away = true; crowd[1].role = "perform"; crowd[2].dockTo = crowd[1];
  for (let n = 0; n < 200; n++) rushes({ n, key: n, now: 0, crafts: crowd, mood: "drop", roll });
  assert.ok(crowd.every((c) => !c.rush), "one free saucer has no one to rush");
});

test("reduced-motion parking never overlaps while there is room", () => {
  for (const [w, h] of [[1280, 860], [1100, 720], [860, 720], [420, 860], [1920, 1080]]) {
    for (let n = 1; n <= 16; n++) {
      const { world, crafts } = room({ n, w, h });
      const spots = parking(crafts.map((c) => c.foot), world);
      assert.equal(spots.length, n);
      // The room has space when the saucers' footprints fit in the body at all, with a margin.
      const area = crafts.reduce((s, c) => s + 4 * c.foot.hw * c.foot.hh, 0), roomy = area < 0.6 * world.body.w * world.body.h;
      let clash = 0;
      for (let i = 0; i < n; i++) for (let j = i + 1; j < n; j++) {
        const a = { ...crafts[i], x: spots[i].x, y: spots[i].y }, c = { ...crafts[j], x: spots[j].x, y: spots[j].y };
        if (touching(a, c)) clash++;
      }
      if (roomy) assert.equal(clash, 0, `${n} saucers in ${w} x ${h}: ${clash} pairs overlap`);
      for (const [i, s] of spots.entries()) assert.ok(s.x - crafts[i].foot.hw + PAD >= 0 && s.x + crafts[i].foot.hw - PAD <= w, `${n} in ${w}: ${s.x} leaves the room`);
    }
  }
});

test("a body too short for the parking grid still parks every saucer somewhere", () => {
  const { world, crafts } = room({ n: 4, w: 1100, h: 720 });
  const short = { ...world, sky: [], body: { ...world.body, h: 40 } };
  const spots = parking(crafts.map((c) => c.foot), short);
  assert.equal(spots.length, 4);
  for (const p of spots) assert.ok(Number.isFinite(p.x) && Number.isFinite(p.y));
});

test("parking puts saucers in open sky first, lowest first, and keeps the art and the name tag off every panel", () => {
  const { world, crafts } = room({ n: 3, w: 1920, h: 1080 });
  assert.ok(world.sky.length > 0);
  const feet = crafts.map((c) => c.foot);
  const spots = parking(feet, world);
  const over = (s, f) => world.panels.some((q) => s.x + f.hw > q.x && s.x - f.hw < q.x + q.w && s.y + f.bottom > q.y && s.y + f.top < q.y + q.h);
  const lowest = Math.max(...world.sky.filter((p) => !over(p, feet[0])).map((p) => p.y));
  assert.equal(spots[0].y, lowest);
  assert.ok(spots.every((s) => world.sky.some((p) => p.x === s.x && p.y === s.y)), "all three found a place in the open");
  assert.ok(spots.every((s, i) => !over(s, feet[i])), "no tag rests on the status bar or a card");
  // The lowest open-sky point is close enough to the status bar that a saucer there would put its tag on it.
  assert.ok(world.sky.some((p) => over(p, feet[0])), "the rule leaves something out");
});

test("open sky is the room's grid minus what the panels cover", () => {
  const b = { x: 0, y: 0, w: 400, h: 300 };
  const all = openSky(b, [], 30, 24);
  assert.ok(all.length > 100 && all.every((p) => p.x >= 30 && p.x <= 370 && p.y >= 30 && p.y <= 270));
  const panel = { x: 100, y: 0, w: 200, h: 300 };
  const some = openSky(b, [panel], 30, 24);
  assert.ok(some.length < all.length && some.every((p) => p.x < 100 || p.x > 300));
});

/** One saucer under a name tag 120 px wide, held to a slot at (640, `slotY`), beside one control kept clear. */
function held(slotY, keep, from) {
  const world = newWorld(roll, { x: 0, y: 0, w: 1280, h: 860 });
  world.keep = [keep];
  world.form.pattern = { id: "held", name: "", emote: "", what: "", odds: () => 0, layout: (list) => list.map(() => ({ x: 640, y: slotY })) };
  const c = newCraft(0, from.x, from.y);
  sizeWorld(world, [c], () => 120);
  return { world, crafts: [c] };
}

/** How far the saucer's art and name tag reach into the control kept clear: 0 when they stay off it. */
const into = (c, k) => {
  const w = Math.min(c.x + c.foot.hw - PAD, k.x + k.w) - Math.max(c.x - c.foot.hw + PAD, k.x);
  const h = Math.min(c.y + c.foot.bottom, k.y + k.h) - Math.max(c.y + c.foot.top, k.y);
  return w > 0 && h > 0 ? Math.min(w, h) : 0;
};

test("a saucer whose slot sits just above a control rests with its name tag off the control", () => {
  const k = scaleFor(1), hh = footprint(k, 120).hh, keep = { x: 520, y: 400 + hh + 1, w: 240, h: 40 };
  const r = held(400, keep, { x: 640, y: 400 });
  fly(r, 6);
  assert.equal(into(r.crafts[0], keep), 0, `the name tag rests ${into(r.crafts[0], keep).toFixed(1)} px into the control`);
});

test("a saucer held off a control on its way to a slot past it holds its name tag off the control", () => {
  const keep = { x: 560, y: 440, w: 160, h: 40 }, r = held(520, keep, { x: 640, y: 300 });
  fly(r, 3);
  let worst = 0, low = 0;
  fly(r, 3, () => { worst = Math.max(worst, into(r.crafts[0], keep)); low = Math.max(low, r.crafts[0].y); }, { from: 3000 });
  assert.ok(low < keep.y, "the saucer crossed the control");
  assert.equal(worst, 0, `the name tag hangs ${worst.toFixed(1)} px into the control`);
});

test("a saucer fades when its name tag alone lies on a control, and not once the tag clears it", () => {
  const c = newCraft(0, 640, 400);
  sizeWorld(newWorld(roll, { x: 0, y: 0, w: 1280, h: 860 }), [c], () => 120);
  const tag = 400 + 50 * scaleFor(1) + 2;
  // Under the art, where only the name tag reaches: more than 0.6 r below the middle, which the fade read before.
  assert.ok(covers(c, { x: 600, y: tag + 3, w: 80, h: 10 }));
  // Beside the art, where only the tag's end reaches.
  assert.ok(covers(c, { x: 640 + 50, y: tag + 3, w: 30, h: 10 }));
  assert.ok(!covers(c, { x: 600, y: 400 + c.foot.bottom + 1, w: 80, h: 10 }));
  assert.ok(!covers(c, { x: 640 + 61, y: tag + 3, w: 30, h: 10 }));
});

test("a saucer shows only clear of every panel, in a box cut at the nearest panels' edges", () => {
  const c = newCraft(0, 640, 400);
  sizeWorld(newWorld(roll, { x: 0, y: 0, w: 1280, h: 860 }), [c], () => 160);
  const top = 400 + c.foot.top, bottom = 400 + c.foot.bottom;
  const header = { x: 0, y: 0, w: 1280, h: 60 }, status = { x: 0, y: bottom, w: 1280, h: 40 };

  assert.deepEqual(openRound(c, []), { left: -FAR, top: -FAR, right: FAR, bottom: FAR });
  assert.deepEqual(openRound(c, [header, status]), { left: -FAR, top: 60, right: FAR, bottom }, "a bar the name tag touches cuts there and hides nothing");

  assert.equal(openRound(c, [header, { x: 0, y: bottom - 1, w: 1280, h: 40 }]), null, "a bar on the name tag");
  assert.equal(openRound(c, [{ x: 0, y: top - 39, w: 1280, h: 40 }]), null, "a card on the dome");
  assert.equal(openRound(c, [{ x: 640 + 70, y: bottom - 10, w: 60, h: 30 }]), null, "a card on the wide tag's end, beside the art");

  const beside = { x: 640 + 80 + 30, y: 300, w: 200, h: 200 };
  assert.deepEqual(openRound(c, [header, beside]), { left: -FAR, top: 60, right: 750, bottom: FAR });
  const corner = { x: 0, y: 0, w: 640 - 80 - 100, h: top - 20 };
  assert.deepEqual(openRound(c, [corner]), { left: 460, top: -FAR, right: FAR, bottom: FAR }, "a panel up and to the left cuts on the side it lies further off");
});

test("reduced motion stills the sky whatever Park says; Park alone parks it and keeps the dance", () => {
  assert.equal(skyMotion(true, false), "still");
  assert.equal(skyMotion(true, true), "still");
  assert.equal(skyMotion(false, true), "park");
  assert.equal(skyMotion(false, false), "fly");
});

/** Ten seconds of a loud mosh pit, every beat rolling rushes, a saucer dashing off each second and
 * one docking with another, each frame run through `advance` for `motion`. Returns how far the
 * saucers strayed from where they began, and the crashes. */
function tenSeconds(motion) {
  const r = room({ n: 8, pattern: "mosh" }), { world, crafts } = r;
  park(crafts, world);
  const start = crafts.map((c) => ({ x: c.x, y: c.y }));
  let strayed = 0, crashed = 0, lastBeat = -1;
  for (let f = 0; f < 600; f++) {
    const now = f * 1000 / 60, bt = now / 500;
    Object.assign(world.form, { bt, bar: Math.floor(bt / 4), section: 0, energy: 0.3, kick: Math.max(0, 1 - (bt % 1) * 4), beatMs: 500 });
    if (Math.floor(bt) !== lastBeat) {
      lastBeat = Math.floor(bt);
      world.form.pattern.beat({ n: lastBeat, key: lastBeat, now, crafts, mood: "drop", roll });
    }
    if (f % 60 === 0) crafts[f / 60 % 8].dash = { dir: 1, until: now + 1100 };
    crafts[1].dockTo = crafts[0];
    crafts[1].dockDy = 30;
    crashed += advance(crafts, 1 / 60, now, world, motion).length;
    for (const [i, c] of crafts.entries()) strayed = Math.max(strayed, Math.hypot(c.x - start[i].x, c.y - start[i].y));
  }
  return { strayed, crashed, crafts };
}

test("a parked sky moves no saucer over ten seconds of rushes, dashes and docks", () => {
  const parked = tenSeconds("park");
  assert.equal(parked.strayed, 0, `a parked saucer strayed ${parked.strayed.toFixed(1)} px`);
  assert.equal(parked.crashed, 0);
  for (const c of parked.crafts) assert.ok(!c.rush && !c.dash && !c.dockTo && c.vx === 0 && c.vy === 0);
  // The same ten seconds flying carry the saucers away and crash them, so the check above can fail.
  const flying = tenSeconds("fly");
  assert.ok(flying.strayed > 100, `flying saucers strayed only ${flying.strayed.toFixed(1)} px`);
  assert.ok(flying.crashed > 0);
});

test("parking a sky puts each saucer at its parking spot, at rest, with no dock, dash or rush", () => {
  const { world, crafts } = room({ n: 5, pattern: "mosh" });
  crafts[0].rush = { to: crafts[1], until: 1e9 };
  crafts[2].dash = { dir: -1, until: 1e9 };
  crafts[3].dockTo = crafts[4];
  crafts[4].vx = 120;
  const spots = parking(crafts.map((c) => c.foot), world);
  park(crafts, world);
  for (const [i, c] of crafts.entries()) {
    assert.deepEqual({ x: c.x, y: c.y }, spots[i]);
    assert.ok(!c.rush && !c.dash && !c.dockTo && c.vx === 0 && c.vy === 0);
  }
});

/** The room page at 1100 x 720 with Keep aliens off the controls on: the header, the stage card, the
 * link bar, Ready to play with `rows` rows and the status bar. n saucers come in from above the window. */
function page({ n, rows = 1, pattern = "drift", lovers = [] }) {
  const bounds = { x: 0, y: 0, w: 1100, h: 720 }, world = newWorld(roll, bounds);
  world.panels = [
    { x: 0, y: 0, w: 1100, h: 50 }, { x: 16, y: 66, w: 1068, h: 248 }, { x: 16, y: 330, w: 1068, h: 40 },
    { x: 16, y: 396, w: 1068, h: 54 + rows * 70 }, { x: 0, y: 684, w: 1100, h: 36 },
  ];
  world.body = { x: 0, y: 50, w: 1100, h: 634 };
  const crafts = Array.from({ length: n }, (_, i) => newCraft(i, 300 + i * 40, -40));
  sizeWorld(world, crafts, (c) => 60 + (c.idx % 3) * 20);
  world.sky = openSky(bounds, world.panels, 50 * scaleFor(n));
  world.offControls = true;
  world.open = openBox(bounds, world.panels, world.gx, world.gy);
  stow(crafts, world);
  world.form.pattern = patternById(pattern);
  world.form.lovers = new Set(lovers);
  return { world, crafts };
}

/** Whether a saucer's art or name tag lies on a panel: the room would hide it. */
const onPanel = (c, panels) => openRound(c, panels) === null;

test("the open space is the box clear of every panel that holds the most saucers, and none when no saucer fits", () => {
  const one = page({ n: 4, rows: 1 }), two = page({ n: 4, rows: 2 });
  assert.deepEqual(one.world.open, { x: 0, y: 520, w: 1100, h: 164 }, "the strip between one row and the status bar");
  assert.equal(two.world.open, null, "two rows leave 94 px, and a saucer takes " + two.world.gy.toFixed(0));
  assert.ok(two.crafts.every((c) => c.hid), "with no open space every saucer hides");
  // A tall column holds fewer saucers than a short strip of a larger area: the strip wins.
  const b = { x: 0, y: 0, w: 1200, h: 820 }, gx = 100, gy = 110;
  const panels = [{ x: 0, y: 0, w: 1010, h: 700 }, { x: 0, y: 813, w: 1200, h: 7 }];
  assert.deepEqual(openBox(b, panels, gx, gy), { x: 0, y: 700, w: 1200, h: 113 });
  assert.equal(openBox(b, [{ x: 0, y: 0, w: 1200, h: 720 }], gx, gy), null);
  assert.deepEqual(within({ hw: 50, hh: 55, dy: 10 }, { x: 0, y: 700, w: 1200, h: 113 }), { x: 50, y: 745, w: 1100, h: 3 });
  assert.equal(within({ hw: 50, hh: 60, dy: 10 }, { x: 0, y: 700, w: 1200, h: 113 }), null);
});

test("kept off the controls, as many saucers fly as the open space holds, by member index; with the setting off none hides", () => {
  const { world, crafts } = page({ n: 16, rows: 1 });
  const room = Math.floor(world.open.w / world.gx) * Math.floor(world.open.h / world.gy), shown = crafts.filter((c) => !c.hid);
  assert.ok(room > 0 && room < 16, `room for ${room}`);
  assert.deepEqual(shown.map((c) => c.idx), [...Array(room).keys()]);
  world.offControls = false;
  stow(crafts, world);
  assert.ok(crafts.every((c) => !c.hid));
});

test("kept off the controls, every pattern flies, rushes, dashes and docks in the open space, and no saucer that shows lies on a panel", () => {
  for (const { id } of PATTERNS) {
    const r = page({ n: 6, rows: 1, pattern: id, lovers: [0, 2] }), { world, crafts } = r;
    let frames = 0, onIt = 0, out = 0;
    // From above the window, a mosh pit's rushes and crashes keep the last saucer out for up to 10 s.
    fly(r, 12, null);
    fly(r, 40, (now) => {
      const f = Math.round(now / (1000 / 60));
      if (f % 90 === 0) crafts[(f / 90) % 6].dash = { dir: f % 180 ? 1 : -1, until: now + 1100 };
      crafts[3].dockTo = (f >> 8) % 2 ? crafts[2] : null;
      crafts[3].dockDy = 30 * scaleFor(6) * 1.35;
      frames++;
      for (const c of crafts) {
        if (c.hid) continue;
        if (onPanel(c, world.panels)) onIt++;
        if (!inside(c, world.open)) out++;
      }
      const o = world.open;
      assert.ok(world.swarm.tx >= o.x && world.swarm.tx <= o.x + o.w && world.swarm.ty >= o.y && world.swarm.ty <= o.y + o.h, `${id}: the swarm's middle left the open space`);
    }, { from: 12000 });
    assert.ok(crafts.every((c) => !c.hid), `${id}: the strip holds all six`);
    assert.equal(onIt, 0, `${id}: a saucer lay on a panel in ${onIt} saucer-frames of ${frames}`);
    assert.equal(out, 0, `${id}: a saucer left the open space in ${out} saucer-frames`);
  }
});

/** Whether the saucer's art and name tag lie inside `r`. */
const inside = (c, r) => c.x - c.foot.hw + PAD >= r.x - 0.5 && c.x + c.foot.hw - PAD <= r.x + r.w + 0.5 && c.y + c.foot.top >= r.y - 0.5 && c.y + c.foot.bottom <= r.y + r.h + 0.5;

test("kept off the controls, a saucer the page left outside the open space flies into it and stays", () => {
  const r = page({ n: 3, rows: 1 }), { world, crafts } = r;
  crafts.forEach((c, i) => Object.assign(c, { x: 200 + i * 300, y: 200 }));
  let home = -1;
  fly(r, 10, (now) => { if (home < 0 && crafts.every((c) => inside(c, world.open))) home = now; });
  assert.ok(home >= 0 && home < 6000, `home after ${home} ms`);
  fly(r, 20, () => assert.ok(crafts.every((c) => inside(c, world.open))), { from: 10000 });
});

test("kept off the controls, saucers park only in the open space, lowest first, apart; one with no room hides", () => {
  const { world, crafts } = page({ n: 16, rows: 1 });
  park(crafts, world);
  const parked = crafts.filter((c) => !c.hid);
  assert.ok(parked.length > 0 && parked.length < 16, `${parked.length} parked`);
  for (const c of parked) assert.ok(inside(c, world.open) && !onPanel(c, world.panels));
  for (const [i, a] of parked.entries()) for (const c of parked.slice(i + 1)) assert.ok(!touching(a, c, 2 * PAD), `${a.idx} and ${c.idx} overlap`);
  assert.equal(Math.max(...parked.map((c) => c.y)), parked[0].y, "the first sits on the lowest row");
  const none = page({ n: 4, rows: 2 });
  park(none.crafts, none.world);
  assert.ok(none.crafts.every((c) => c.hid));
  assert.deepEqual(parking(none.crafts.map((c) => c.foot), none.world), [null, null, null, null]);
});
