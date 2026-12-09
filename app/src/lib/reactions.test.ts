// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { REACTION_MS, REACTIONS } from "./bubbles.ts";
import { freshPose } from "./pose.ts";
import { MOTIONS, REACT_MS, beamAt, kindOf, motionOf, react, trailAt } from "./reactions.ts";

const motions = REACTIONS.filter((r) => !r.scene).map((r) => r.name);

test("every reaction that is not a scene has a motion, and the scenes have none", () => {
  assert.equal(REACT_MS, REACTION_MS);
  assert.equal(motions.length, 11);
  assert.deepEqual(Object.keys(MOTIONS).sort(), [...motions].sort());
  assert.deepEqual(REACTIONS.map((r) => kindOf(r.name)), REACTIONS.map((r) => (r.scene ? r.name === "flyby" ? "flyby" : "beam" : "motion")));
});

const numbers = (P) => Object.entries(P).filter(([, v]) => typeof v === "number");

test("every motion poses the saucer with finite numbers through its 2.6 s, on and off the beat", () => {
  for (const name of motions) {
    for (let q = 0; q <= 1.0001; q += 0.01) for (const bt of [0, 0.3, 17.25, 400.9]) {
      const P = freshPose();
      react(P, name, q, bt, true);
      for (const [k, v] of numbers(P)) assert.ok(Number.isFinite(v), `${name} ${k} at q=${q}: ${v}`);
      if (P.arms) for (const a of P.arms) assert.ok(a >= 0 && a <= 190, `${name} arm ${a}`);
    }
  }
});

test("a reaction starts and ends at rest: the saucer is where it was, and the badge is all that stays", () => {
  for (const name of motions) {
    for (const q of [0, 1]) {
      const P = freshPose();
      react(P, name, q, 0, true);
      assert.ok(Math.abs(P.dx) < 0.5 && Math.abs(P.dy) < 0.5, `${name} at ${q}: moved ${P.dx}, ${P.dy}`);
      assert.ok(Math.abs(P.ry) < 0.5 && Math.abs(P.rx) < 0.5 && Math.abs(P.domeY) < 0.5, `${name} at ${q}: rider moved`);
      if (name !== "dizzy") assert.ok(Math.abs(P.rot) < 0.5 && Math.abs(P.sx - 1) < 0.01, `${name} at ${q}: turned or stretched`);
    }
  }
});

test("a motion changes the pose in the middle, and its still pose differs from rest", () => {
  const rest = freshPose();
  for (const name of motions) {
    const mid = freshPose();
    react(mid, name, 0.5, 0.5, true);
    assert.notDeepEqual(mid, rest, `${name} at q=0.5 does nothing`);
    const still = freshPose();
    react(still, name, 0.5, 0.5, false);
    assert.notDeepEqual(still, rest, `${name}'s still pose is the rest pose`);
  }
});

test("the new reactions do what their lines say", () => {
  const at = (name, q, bt) => { const P = freshPose(); react(P, name, q, bt, true); return P; };
  // Headbang: head down on the beat, up again before the next.
  assert.ok(at("headbang", 0.5, 4.0).ry > 7 && at("headbang", 0.5, 4.4).ry < 1);
  assert.ok(at("headbang", 0.5, 4.5).ry > 7, "twice a beat");
  assert.deepEqual(at("headbang", 0.5, 4.0).arms, [165, 165]);
  // Dizzy: spins out first, then wobbles seeing stars.
  assert.ok(Math.abs(at("dizzy", 0.1, 0).sx) < 1 && at("dizzy", 0.1, 0).spark === 0);
  assert.ok(at("dizzy", 0.6, 0).spark > 0.9);
  // Hype: both arms up, jumping on every beat, confetti to start only.
  assert.ok(at("hype", 0.5, 7.5).dy < -13 && Math.abs(at("hype", 0.5, 7.0).dy) < 1);
  assert.ok(at("hype", 0.2, 0).confetti >= 0 && at("hype", 0.8, 0).confetti === -1);
  assert.ok(at("hype", 0.5, 0).arms.every((a) => a > 160));
});

test("a name this app does not know falls back to the Alien motion and throws nothing", () => {
  for (const name of ["", "nope", "tractorBeam", "flyby", "__proto__", "constructor", "toString"]) {
    assert.equal(motionOf(name), MOTIONS.alien, name);
    const P = freshPose();
    assert.doesNotThrow(() => react(P, name, 0.5, 3.2, true));
    assert.doesNotThrow(() => react(P, name, 0.5, 3.2, false));
  }
  assert.equal(kindOf("nope"), "motion");
  assert.equal(kindOf("tractorBeam"), "beam");
  assert.equal(kindOf("flyby"), "flyby");
});

test("a q outside 0 to 1 is held to it, so a late frame never poses past the end", () => {
  const a = freshPose(), b = freshPose();
  react(a, "invader", 1.3, 0, true);
  react(b, "invader", 1, 0, true);
  assert.deepEqual(a, b);
  const c = freshPose(), d = freshPose();
  react(c, "invader", -2, 0, true);
  react(d, "invader", 0, 0, true);
  assert.deepEqual(c, d);
});

test("the tractor beam fades in and out over 400 ms, and holds at 0.85 when still; the trail fades over 500 ms", () => {
  assert.equal(beamAt(REACT_MS, true), 0);
  assert.equal(beamAt(REACT_MS - 200, true), 0.45);
  assert.equal(beamAt(1300, true), 0.9);
  assert.ok(beamAt(100, true) < 0.25 && beamAt(0, true) === 0);
  assert.equal(beamAt(500, false), 0.85);
  assert.equal(trailAt(2000, true), 1);
  assert.equal(trailAt(250, true), 0.5);
  assert.equal(trailAt(1, false), 0.9);
});
