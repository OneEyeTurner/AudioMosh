// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  COVERS, DEFAULT_MARK, GROUPS, KIND_LABEL, MARK, MARKS, MARK_IDS, POSE_KEYS, SILENT, STILL, markOf, markShows, moves, pose, shownMark,
  spinRate, wearing,
} from "./marks.ts";
import { SHAPES, fromOld } from "./look.ts";
import { DEFAULT_AVATAR } from "./avatar.ts";

// The enum in `mosh-core`, read from the source: its variants in wire order, doc comments and
// attributes left out.
const RUST = readFileSync(new URL("../../../crates/mosh-core/src/mark.rs", import.meta.url), "utf8");
const body = RUST.match(/pub enum StageMark \{([^}]*)\}/)[1];
const VARIANTS = body
  .split("\n")
  .map((l) => l.trim())
  .filter((l) => l && !l.startsWith("//") && !l.startsWith("#["))
  .map((l) => l.replace(/,$/, ""));
const camel = (s) => s[0].toLowerCase() + s.slice(1);

test("the marks match mosh-core's StageMark, in wire order, with the ring as the default", () => {
  assert.equal(VARIANTS.length, 15);
  assert.deepEqual([...MARK_IDS], VARIANTS.map(camel));
  assert.deepEqual(MARKS.map((m) => m.id), [...MARK_IDS]);
  assert.match(body, /#\[default\]\s*Ring,/);
  assert.equal(DEFAULT_MARK, "ring");
});

test("every mark has a name, a line, a group in the picker's order and a kind", () => {
  const groups = GROUPS.map((g) => g.id);
  assert.deepEqual(groups, ["practical", "thematic", "aura", "silly"]);
  // The picker lists the groups in order, so their marks follow each other in the list.
  assert.deepEqual(MARKS.map((m) => groups.indexOf(m.group)), MARKS.map((m) => groups.indexOf(m.group)).sort((a, b) => a - b));
  for (const m of MARKS) {
    assert.ok(m.name && m.line.endsWith("."), m.id);
    assert.ok(KIND_LABEL[m.kind], m.id);
    assert.ok(m.anchor === "body" || m.anchor === "head", m.id);
  }
  assert.equal(new Set(MARKS.map((m) => m.name)).size, MARKS.length);
  assert.deepEqual(MARKS.filter((m) => m.group === "practical").map((m) => m.id), ["ring", "star", "eq", "pulse"]);
  assert.deepEqual(MARKS.filter((m) => !moves(m.id)).map((m) => m.id), ["ring", "star"]);
});

test("an id this app does not know is the ring", () => {
  assert.equal(markOf("partyHat"), "partyHat");
  assert.equal(markOf("cowFan"), "cowFan");
  for (const x of ["", "PartyHat", "party_hat", "toString", "__proto__", null, undefined, 3, {}]) assert.equal(markOf(x), "ring", String(x));
});

test("the room shows each member's pick, or the ring for others when asked; yours always shows", () => {
  assert.equal(shownMark("moon", "theirs", false), "moon");
  assert.equal(shownMark("moon", "ring", false), "ring");
  assert.equal(shownMark("moon", "ring", true), "moon");
  assert.equal(shownMark("moon", "theirs", true), "moon");
});

test("a saucer playing a showpiece keeps the marks on the head and hides the rest", () => {
  for (const id of MARK_IDS) assert.equal(markShows(id, false), true, id);
  assert.deepEqual(MARK_IDS.filter((id) => markShows(id, true)), ["signal", "partyHat", "shades", "stache"]);
});

test("the still pose holds every mark in place, and a silent stage rests the Mini EQ", () => {
  for (const p of [STILL, SILENT]) {
    assert.deepEqual(Object.keys(p).sort(), [...POSE_KEYS].sort());
    for (const k of POSE_KEYS) assert.ok(Number.isFinite(p[k]), k);
  }
  assert.deepEqual([SILENT.l0, SILENT.l1, SILENT.l2], [0, 0, 0]);
  assert.ok(STILL.l0 > 0 && STILL.l1 > 0 && STILL.l2 > 0);
  assert.deepEqual({ ...SILENT, l0: 0, l1: 0, l2: 0 }, { ...STILL, l0: 0, l1: 0, l2: 0 });
  assert.equal(STILL.k, 0, "no kick");
});

test("a moving pose follows the beat: a kick on it, the moon once a bar, one star a beat", () => {
  const levels = [255, 255, 128, 128, 128, 0, 0];
  const at = (beats) => pose(beats, 0.3, levels, 0);
  for (const b of [0, 0.25, 1.5, 7.9, 1234.5]) for (const k of POSE_KEYS) assert.ok(Number.isFinite(at(b)[k]), `${k} at ${b}`);
  assert.equal(at(4).k, 1);
  assert.ok(at(4.5).k < 0.06);
  // The moon is where it was a bar ago.
  assert.ok(Math.abs(at(1.3).mc - at(5.3).mc) < 1e-9 && Math.abs(at(1.3).ms - at(5.3).ms) < 1e-9);
  assert.ok(Math.abs(at(1.3).mc - at(3.3).mc) > 0.5);
  // On beat n the brightest star is n mod 5.
  for (let n = 0; n < 10; n++) {
    const p = at(n);
    const stars = [p.c0, p.c1, p.c2, p.c3, p.c4];
    assert.equal(stars.indexOf(Math.max(...stars)), n % 5, `beat ${n}`);
  }
  // The Mini EQ's bars are the bass, the middle and the top of the levels.
  assert.deepEqual([at(0).l0, at(0).l1, at(0).l2].map((v) => Math.round(v * 100) / 100), [1, 0.5, 0]);
  assert.equal(at(0).e, 1);
  assert.equal(pose(0, 0, levels, 0).e, 0);
  assert.ok(spinRate(0.5) > spinRate(0));
});

test("before the first kick the beat's parts rest as in the still pose and the levels' parts move", () => {
  const levels = [255, 255, 128, 128, 128, 0, 0];
  const p = pose(null, 0.3, levels, 40);
  for (const k of POSE_KEYS) assert.ok(Number.isFinite(p[k]), k);
  const flow = { e: 1, sp: 40, l0: 1, l1: p.l1, l2: 0 };
  assert.deepEqual(p, { ...STILL, ...flow });
  assert.ok(Math.abs(p.l1 - 0.5) < 0.01);
});

test("a head mark takes the place of the alien's own hat or glasses, and nothing else", () => {
  const look = { ...fromOld(DEFAULT_AVATAR), hat: "crown", glasses: "round" };
  assert.deepEqual(wearing(look, "partyHat"), { ...look, hat: "none" });
  assert.deepEqual(wearing(look, "shades"), { ...look, glasses: "none" });
  for (const id of MARK_IDS) {
    if (!COVERS[id]) assert.equal(wearing(look, id), look, id);
    // Only a mark on the head covers a part, and "none" is a hat and a pair of glasses this build draws.
    else assert.equal(MARK[id].anchor, "head", id);
  }
  assert.equal(wearing(look, null), look);
  assert.ok(SHAPES.hat.some((o) => o.id === "none") && SHAPES.glasses.some((o) => o.id === "none"));
});
