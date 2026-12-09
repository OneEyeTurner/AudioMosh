// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { OPTIONS } from "./avatar.ts";
import {
  DEFAULT_SAUCER, DOME_RGB, LABELS, LIGHT_RGB, PAINT_RGB, PARTS, RIM, SAUCER,
  describeSaucer, fromAlien, labelOf, positionOf, randomSaucer, safeSaucer, sameSaucer, stepSaucer,
} from "./saucer.ts";

const RUST_PATH = new URL("../../../crates/mosh-core/src/saucer.rs", import.meta.url);

// The saucer's enums in `mosh-core`, once that file is in the tree: `Name { A, B, ... }`.
test("the options match mosh-core's enums, part by part and in wire order", { skip: !existsSync(RUST_PATH) && "crates/mosh-core/src/saucer.rs is not in this tree yet" }, () => {
  const src = readFileSync(RUST_PATH, "utf8").replace(/\/\/[^\n]*/g, "").replace(/#\[[^\]]*\]/g, "");
  const camel = (s) => s[0].toLowerCase() + s.slice(1);
  const NAMES = { hull: "Hull", paint: "Paint", lights: "Lights", dome: "Dome", trim: "Trim" };
  assert.deepEqual(Object.keys(SAUCER), ["hull", "paint", "lights", "dome", "trim"]);
  for (const [part, name] of Object.entries(NAMES)) {
    const body = src.match(new RegExp(`(?:enum\\s+)?\\b${name}\\s*\\{([^}]*)\\}`))?.[1];
    assert.ok(body, `${name} is in saucer.rs`);
    assert.deepEqual([...SAUCER[part]], body.split(",").map((v) => v.trim()).filter(Boolean).map(camel), part);
  }
});

test("every option has a name, a colour where it has one, and a rim where the hull needs it", () => {
  for (const p of PARTS) {
    assert.deepEqual(Object.keys(LABELS[p]), [...SAUCER[p]], p);
    assert.equal(new Set(Object.values(LABELS[p])).size, SAUCER[p].length, `${p}: no two options share a name`);
  }
  assert.deepEqual(Object.keys(PAINT_RGB), [...SAUCER.paint]);
  assert.deepEqual(Object.keys(LIGHT_RGB), SAUCER.lights.filter((l) => l !== "rainbow"));
  assert.deepEqual(Object.keys(DOME_RGB), SAUCER.dome.filter((d) => d !== "open"));
  assert.deepEqual(Object.keys(RIM), [...SAUCER.hull]);
  assert.ok(Object.values({ ...PAINT_RGB, ...LIGHT_RGB, ...DOME_RGB }).every((c) => /^#[0-9a-f]{6}$/.test(c)));
});

const alien = (over) => ({ head: "round", eyes: "two", look: "googly", mouth: "smile", top: "antennae", extra: "plain", skin: "lime", backdrop: "night", ...over });

test("a saucer drawn from an alien follows the contract's sums", () => {
  // The default alien: head 0, eyes 1, skin 0, backdrop 0, extra 0.
  assert.deepEqual(fromAlien(alien({})), { hull: "classic", paint: "mint", lights: "lemon", dome: "mint", trim: "plain" });
  // head bean (2), eyes four (3), skin silver (11), backdrop sand (9), extra blush (4).
  const s = fromAlien(alien({ head: "bean", eyes: "four", skin: "silver", backdrop: "sand", extra: "blush" }));
  assert.deepEqual(s, { hull: "ringed", paint: SAUCER.paint[(11 + 3) % 10], lights: SAUCER.lights[9 % 6], dome: "amber", trim: "stars" });
});

test("a saucer drawn from an alien is a pure function of it, and never has an open top", () => {
  const seen = new Set();
  for (const eyes of OPTIONS.eyes)
    for (const head of OPTIONS.head)
      for (const skin of OPTIONS.skin)
        for (const backdrop of OPTIONS.backdrop)
          for (const extra of OPTIONS.extra) {
            const a = alien({ eyes, head, skin, backdrop, extra });
            const s = fromAlien(a);
            assert.deepEqual(fromAlien({ ...a }), s);
            assert.notEqual(s.dome, "open");
            for (const p of PARTS) assert.ok(SAUCER[p].includes(s[p]), `${p}: ${s[p]}`);
            for (const p of PARTS) seen.add(`${p}:${s[p]}`);
          }
  // Every option shows up for someone, but the domes past the alien's four eyes: violet and the open top.
  for (const p of PARTS) for (const o of SAUCER[p]) if (!(p === "dome" && (o === "open" || o === "violet"))) assert.ok(seen.has(`${p}:${o}`), `${p}:${o}`);
});

test("safeSaucer takes each part it does not know from the alien, and keeps the rest", () => {
  const a = alien({ head: "blob", skin: "coral" });
  const base = fromAlien(a);
  assert.deepEqual(safeSaucer(null, a), base);
  assert.deepEqual(safeSaucer({}, a), base);
  assert.deepEqual(safeSaucer({ hull: "pod", paint: "no such paint", lights: 3, dome: "open" }, a), { ...base, hull: "pod", dome: "open" });
  assert.deepEqual(safeSaucer({ hull: "pod", paint: "gold", lights: "cyan", dome: "rose", trim: "flames", extra: 1 }, a), { hull: "pod", paint: "gold", lights: "cyan", dome: "rose", trim: "flames" });
});

test("steppers wrap round both ways and say where they stand", () => {
  let s = { ...DEFAULT_SAUCER };
  assert.equal(stepSaucer(s, "hull", -1).hull, "pod");
  assert.equal(stepSaucer({ ...s, hull: "pod" }, "hull", 1).hull, "classic");
  assert.equal(stepSaucer(s, "trim", 1).trim, "stripe");
  assert.equal(positionOf(s, "hull"), "1 of 4");
  assert.equal(positionOf({ ...s, trim: "stars" }, "trim"), "5 of 5");
  for (const p of PARTS) for (let i = 0; i < SAUCER[p].length; i++) s = stepSaucer(s, p, 1);
  assert.deepEqual(s, DEFAULT_SAUCER);
  assert.equal(stepSaucer(s, "paint", 1).hull, s.hull, "a step changes one part");
});

test("a random saucer covers every option, from a seeded draw", () => {
  let x = 7;
  const rand = () => ((x = (x * 16807) % 2147483647) - 1) / 2147483646;
  const seen = new Set();
  for (let i = 0; i < 400; i++) for (const p of PARTS) seen.add(`${p}:${randomSaucer(rand)[p]}`);
  for (const p of PARTS) for (const o of SAUCER[p]) assert.ok(seen.has(`${p}:${o}`), `${p}:${o}`);
  assert.deepEqual(randomSaucer(() => 0.999999), { hull: "pod", paint: "snow", lights: "rainbow", dome: "open", trim: "stars" });
});

test("a saucer in words names every part, and a screen reader hears the open top", () => {
  assert.equal(describeSaucer({ hull: "classic", paint: "cobalt", lights: "rainbow", dome: "clear", trim: "stars" }), "Cobalt classic saucer, rainbow lights, clear dome, trim: stars");
  assert.match(describeSaucer({ ...DEFAULT_SAUCER, hull: "flat", dome: "open" }), /Silver flat disc saucer, lemon lights, open top dome, trim: nothing/);
  assert.equal(labelOf("dome", "open"), "Open top");
  assert.ok(sameSaucer(DEFAULT_SAUCER, { ...DEFAULT_SAUCER }));
  assert.ok(!sameSaucer(DEFAULT_SAUCER, { ...DEFAULT_SAUCER, trim: "stars" }));
});
