// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { MOVES, RARITIES, RARITY, beatsFor, moveById, shareOf } from "./moves.ts";
import { freshPose } from "./pose.ts";

const count = (r) => MOVES.filter((m) => m.rarity === r).length;

test("there are 19 moves: five uncommon, five rare and nine legendary, each with its own id and name", () => {
  assert.equal(MOVES.length, 19);
  assert.deepEqual(RARITIES.map(count), [5, 5, 9]);
  assert.equal(new Set(MOVES.map((m) => m.id)).size, 19);
  assert.equal(new Set(MOVES.map((m) => m.name)).size, 19);
  assert.equal(new Set(MOVES.map((m) => m.emote)).size, 19);
  for (const m of MOVES) {
    assert.ok(m.what.endsWith(".") && m.stillText.endsWith("."), m.id);
    assert.equal(moveById(m.id), m);
  }
  assert.equal(moveById("nope"), undefined);
});

test("the rarities' odds are 10, 5 and 1 in 16 and each move shares its rarity's odds", () => {
  assert.equal(RARITIES.reduce((s, r) => s + RARITY[r].odds, 0), 1);
  assert.deepEqual(RARITIES.map((r) => RARITY[r].odds * 16), [10, 5, 1]);
  assert.deepEqual(RARITIES.map((r) => RARITY[r].coolS), [30, 60, 150]);
  assert.equal(shareOf(moveById("warp")), 1 / 8);
  assert.equal(shareOf(moveById("gravity")), 1 / 16);
  assert.equal(shareOf(moveById("cow")), 1 / 144);
  assert.equal(MOVES.reduce((s, m) => s + shareOf(m), 0).toFixed(12), "1.000000000000");
});

test("a move lasts 2 to 4 seconds at any tempo", () => {
  for (const bpm of [60, 90, 122, 140, 174, 200]) {
    const beatMs = 60000 / bpm;
    for (const m of MOVES) {
      const ms = beatsFor(m, beatMs) * beatMs;
      // At a very fast tempo the 2 s floor rounds up to whole beats, so it may run a beat over 4 s only when no whole number of beats fits.
      assert.ok(ms >= 2000 - 1e-6 && ms <= 4000 + beatMs, `${m.id} at ${bpm} BPM: ${ms} ms`);
    }
  }
  // At 122 BPM, the review page's tempo.
  assert.deepEqual(MOVES.map((m) => beatsFor(m, 60000 / 122)), [5, 5, 6, 5, 5, 5, 6, 7, 5, 6, 7, 7, 8, 7, 8, 8, 7, 7, 7]);
});

const numbers = (P) => Object.entries(P).filter(([, v]) => typeof v === "number");

test("every move poses the saucer with finite numbers from its first beat to its last, and its alpha stays visible to fade", () => {
  for (const m of MOVES) {
    for (const role of ["perform", "crew"]) for (const dir of [1, -1]) {
      const L = beatsFor(m, 60000 / 122);
      for (let b = -0.5; b <= L + 0.5; b += 0.05) {
        const P = freshPose();
        m.pose(P, b, L, { dir, role });
        for (const [k, v] of numbers(P)) assert.ok(Number.isFinite(v), `${m.id} ${k} at ${b}: ${v}`);
        assert.ok(P.alpha >= 0 && P.alpha <= 1, `${m.id} alpha ${P.alpha}`);
        if (P.arms) for (const a of P.arms) assert.ok(Number.isFinite(a) && a >= 0 && a <= 190, `${m.id} arm ${a}`);
      }
    }
  }
});

test("a move starts and ends at rest: the saucer is where it was, up to whole turns", () => {
  for (const m of MOVES) {
    const L = beatsFor(m, 60000 / 122);
    // The last frame is just before the end: a move plays while b is under L.
    for (const b of [0, L - 0.01]) {
      const P = freshPose();
      m.pose(P, b, L, { dir: 1, role: "perform" });
      const turns = ((P.rot % 360) + 360) % 360;
      assert.ok(Math.abs(P.dx) < 1.5 && Math.abs(P.dy) < 1.5, `${m.id} at ${b}: moved by ${P.dx}, ${P.dy}`);
      assert.ok(Math.min(turns, 360 - turns) < 1.5, `${m.id} at ${b}: turned by ${P.rot}`);
      // A squash is the one thing a move may begin with: Beam Pogo starts on a landing. Supernova
      // keeps the size it charged to for its burst and snaps back when the burst ends, as the review page does.
      if (m.id !== "nova") assert.ok(Math.abs(P.sx - 1) < 0.1 && Math.abs(P.sy - 1) < 0.15, `${m.id} at ${b}: stretched ${P.sx}, ${P.sy}`);
      assert.ok(Math.abs(P.rs - 1) < 0.05 && Math.abs(P.ry) < 1.5 && Math.abs(P.domeY) < 1.5, `${m.id} at ${b}: rider or dome moved`);
      assert.ok(Math.abs(P.bs - 1) < 0.05 && Math.abs(P.by) < 1.5, `${m.id} at ${b}: body moved`);
    }
  }
});

test("every move shows something different in its reduced-motion pose, with finite numbers", () => {
  const rest = freshPose();
  for (const m of MOVES) {
    const P = freshPose();
    m.still(P, { dir: 1, role: "perform" });
    for (const [k, v] of numbers(P)) assert.ok(Number.isFinite(v), `${m.id} ${k}`);
    assert.notDeepEqual(P, rest, `${m.id}'s still pose is the rest pose`);
  }
});

test("only the Mothership takes a second saucer, and it poses the two differently", () => {
  assert.deepEqual(MOVES.filter((m) => m.crew).map((m) => m.id), ["mother"]);
  const m = moveById("mother");
  const lead = freshPose(), crew = freshPose();
  m.pose(lead, 3, 7, { dir: 1, role: "perform" });
  m.pose(crew, 3, 7, { dir: 1, role: "crew" });
  assert.equal(lead.rot, 0);
  assert.ok(crew.rot > 90);
  assert.ok(lead.beam > 0 && crew.beam === 0);
});

test("a move writes the fields its text promises", () => {
  const at = (id, b, ctx = { dir: 1, role: "perform" }) => {
    const P = freshPose();
    const m = moveById(id);
    m.pose(P, b, beatsFor(m, 60000 / 122), ctx);
    return P;
  };
  assert.ok(at("warp", 1).alpha < 0.5, "Warp Hop blinks out");
  assert.equal(at("warp", 2).dx, 64, "and comes back a saucer away");
  assert.equal(at("warp", 2, { dir: -1, role: "perform" }).dx, -64, "toward the middle of the room");
  assert.ok(at("dome", 1.5).domeY < -20, "Dome Pop lifts the lid");
  assert.ok(at("crop", 2.5).ringA > 0.5 && at("crop", 2.5).dy > 10, "Crop Circle sinks and glows");
  assert.equal(at("peek", 2).duck, true, "Peekaboo ducks");
  assert.ok(at("gravity", 2.5).rot > 170, "Gravity Flip hangs upside down");
  assert.ok(at("cow", 3).cow > 0.9, "Cow Lift has a cow");
  assert.ok(at("hole", 2).hole > 0.5, "Black Hole opens a hole");
  assert.ok(at("hyper", 2.5).dy < -100, "Hyperdrive leaves");
  assert.ok(at("clone", 3).clone > 0.9, "Triple Clone splits");
  assert.ok(at("mega", 3).rs > 2, "Mega Alien grows");
  assert.ok(at("disco", 4).disco > 0.9, "Disco Ball lowers");
});
