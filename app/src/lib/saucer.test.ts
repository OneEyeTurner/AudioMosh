// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { OPTIONS } from "./avatar.ts";
import {
  MAX_SAUCER_BYTES, SAUCER, SAUCER_COLOR_SLOTS, SAUCER_PARTS, SAUCER_SHAPES, SAUCER_SHAPE_SLOTS, SAUCER_SLOTS,
  decode, describeSaucer, encode, fromAlien, fromOld, nearestOldSaucer, parse, randomize, safeSaucer, saucerRole, tileLook,
} from "./saucer.ts";
import { CLASSIC, classics, color, hueByte, validColor } from "./look.ts";

const PARTS = Object.keys(SAUCER);
const RUST_PATH = new URL("../../../crates/mosh-core/src/saucer.rs", import.meta.url);
const CASES = JSON.parse(readFileSync(new URL("./saucer.cases.json", import.meta.url), "utf8"));

function seeded(seed) {
  let x = seed >>> 0 || 1;
  return () => {
    x ^= x << 13; x >>>= 0;
    x ^= x >>> 17;
    x ^= x << 5; x >>>= 0;
    return x / 2 ** 32;
  };
}

test("the options match mosh-core's enums, part by part and in wire order", () => {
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


test("the slots are the contract's, in its order, with its option counts and ids", () => {
  assert.deepEqual([...SAUCER_SLOTS], CASES.slots.map((s) => s.key));
  assert.equal(CASES.slots.length, 13);
  for (const s of CASES.slots) {
    if (s.kind === "shape") {
      assert.ok(SAUCER_SHAPE_SLOTS.includes(s.key), s.key);
      assert.equal(SAUCER_SHAPES[s.key].length, s.count, s.key);
      assert.deepEqual(SAUCER_SHAPES[s.key].map((x) => x.id), CASES.options[s.key], s.key);
    } else {
      assert.ok(SAUCER_COLOR_SLOTS.includes(s.key), s.key);
      assert.equal(classics(saucerRole(s.key)).length, s.classics, s.key);
    }
  }
});

test("fromOld matches every case in saucer.cases.json", () => {
  for (const c of CASES.fromOld) assert.deepEqual(encode(fromOld(c.saucer)), c.want);
});

test("parse matches every case in saucer.cases.json", () => {
  for (const c of CASES.parse) {
    const got = parse(c.bytes, c.saucer);
    assert.deepEqual(got && encode(got), c.want, c.why);
  }
  assert.equal(CASES.maxBytes, MAX_SAUCER_BYTES);
});

test("a refused look draws as the member's #153 saucer, and so does anything that is not bytes", () => {
  const c = CASES.parse.at(-1);
  assert.deepEqual(decode(c.bytes, c.saucer), fromOld(c.saucer));
  for (const none of [undefined, null, {}, "0,1", 7]) assert.deepEqual(decode(none, c.saucer), fromOld(c.saucer));
});

const ALL_OLD = (() => {
  const all = [];
  for (const hull of SAUCER.hull) for (const paint of SAUCER.paint) for (const lights of SAUCER.lights) for (const dome of SAUCER.dome) for (const trim of SAUCER.trim) all.push({ hull, paint, lights, dome, trim });
  return all;
})();

test("every one of #153's 7,200 saucers comes back exactly through the look and the nearest-old rule", () => {
  assert.equal(ALL_OLD.length, 7200);
  for (const s of ALL_OLD) {
    assert.deepEqual(nearestOldSaucer(fromOld(s)), s, JSON.stringify(s));
    assert.deepEqual(nearestOldSaucer(decode(encode(fromOld(s)), s)), s, JSON.stringify(s));
  }
});

test("each list starts with #153's options in its order, and each new one names an old stand-in", () => {
  assert.deepEqual(SAUCER_SHAPES.hull.slice(0, 4).map((x) => x.id), [...SAUCER.hull]);
  assert.deepEqual(SAUCER_SHAPES.hull.slice(4).map((x) => [x.id, x.old]), [["bell", "classic"], ["stacked", "classic"], ["wedge", "flat"], ["teacup", "pod"], ["jelly", "pod"], ["orb", "ringed"]]);
  assert.deepEqual(SAUCER_SHAPES.pattern.slice(0, 3).map((x) => x.id), ["none", "stripe", "checks"]);
  assert.deepEqual(SAUCER_SHAPES.decal.slice(0, 3).map((x) => x.id), ["none", "flames", "stars"]);
  for (const slot of ["pattern", "decal", "dome"]) for (const op of SAUCER_SHAPES[slot].slice(3)) assert.ok(op.old, `${slot}.${op.id}`);
  for (const op of SAUCER_SHAPES.pattern.slice(3)) assert.ok(["stripe", "checks"].includes(op.old), op.id);
  for (const op of SAUCER_SHAPES.decal.slice(3)) assert.ok(["flames", "stars"].includes(op.old), op.id);
  for (const slot of SAUCER_SHAPE_SLOTS) {
    assert.equal(new Set(SAUCER_SHAPES[slot].map((x) => x.id)).size, SAUCER_SHAPES[slot].length, `${slot} ids are unique`);
    assert.equal(new Set(SAUCER_SHAPES[slot].map((x) => x.label)).size, SAUCER_SHAPES[slot].length, `${slot} labels are unique`);
    for (const op of SAUCER_SHAPES[slot]) assert.ok(op.label.length > 0, `${slot}.${op.id}`);
  }
});

test("the saucer's classics are #153's palettes, in its order", () => {
  const names = (slot) => classics(saucerRole(slot)).map((k) => k.id);
  assert.deepEqual(names("paint"), [...SAUCER.paint]);
  assert.deepEqual(names("lightColor"), [...SAUCER.lights]);
  assert.deepEqual(names("domeTint"), SAUCER.dome.filter((d) => d !== "open"));
  assert.deepEqual([names("trailColor"), names("patternColor"), names("decalColor")], [["lights"], ["ink"], ["natural"]]);
  const hexes = (slot) => classics(saucerRole(slot)).map((k) => k.v);
  assert.deepEqual(hexes("paint"), ["#cbd5e1", "#94a3b8", "#60a5fa", "#6ee7b7", "#c4b5fd", "#fdba74", "#fb7185", "#facc15", "#2dd4bf", "#f1f5f9"]);
  assert.deepEqual(hexes("domeTint"), ["#e0f2fe", "#a7f3d0", "#fecdd3", "#fde68a", "#ddd6fe"]);
  assert.deepEqual(hexes("lightColor"), ["#fde047", "#67e8f9", "#f9a8d4", "#bef264", "#ffffff", "rainbow"]);
  assert.equal(color(saucerRole("lightColor"), CLASSIC + 5).hex, null, "the rainbow is a word the drawing turns into six colors");
  assert.equal(color(saucerRole("patternColor"), CLASSIC).hex, "#1e1433");
  assert.equal(color(saucerRole("paint"), hueByte(13, 3)).name, "Cyan, clear");
  assert.ok(validColor(saucerRole("paint"), 209) && !validColor(saucerRole("paint"), 210));
  assert.ok(validColor("patternColor", 200) && validColor(saucerRole("patternColor"), 200), "the alien's pattern color and the saucer's are two roles");
  assert.equal(color("patternColor", CLASSIC).name, "Skin shade");
  assert.equal(color(saucerRole("patternColor"), CLASSIC).name, "Ink");
});

test("every part is a lock over its shape and its color, and the parts cover every slot once", () => {
  const seen = SAUCER_PARTS.flatMap((p) => [...p.shapes, ...(p.color ? [p.color] : [])]);
  assert.deepEqual([...seen].sort(), [...SAUCER_SLOTS].sort());
  assert.deepEqual(SAUCER_PARTS.map((p) => p.label), ["Hull", "Dome", "Rim", "Lights", "Trail", "Pattern", "Decal"]);
  assert.deepEqual(SAUCER_PARTS.filter((p) => !p.color).map((p) => p.key), ["rim"]);
});

test("a new shape flies as the #153 option its entry names, and a decal comes before a pattern", () => {
  const base = fromOld({ hull: "classic", paint: "gold", lights: "lime", dome: "rose", trim: "plain" });
  const hull = (id) => nearestOldSaucer({ ...base, hull: id }).hull;
  assert.deepEqual(SAUCER_SHAPES.hull.map((x) => hull(x.id)), ["classic", "flat", "ringed", "pod", "classic", "classic", "flat", "pod", "pod", "ringed"]);
  for (const dome of ["tall", "faceted", "fishbowl", "cage", "bubble"]) assert.equal(nearestOldSaucer({ ...base, dome }).dome, "rose", dome);
  assert.equal(nearestOldSaucer({ ...base, dome: "open" }).dome, "open");
  const trim = (over) => nearestOldSaucer({ ...base, ...over }).trim;
  assert.equal(trim({ pattern: "dots" }), "checks");
  assert.equal(trim({ pattern: "waves" }), "stripe");
  assert.equal(trim({ decal: "moon" }), "stars");
  assert.equal(trim({ decal: "bolt" }), "flames");
  assert.equal(trim({ pattern: "checks", decal: "heart" }), "flames", "a decal before a pattern");
  assert.equal(trim({ pattern: "checks", decal: "none" }), "checks");
  assert.equal(trim({}), "plain");
  // A rim, a trail and the lights' style never reach the old saucer.
  assert.deepEqual(nearestOldSaucer({ ...base, rim: "spikes", trail: "comet", lights: "runway" }), nearestOldSaucer(base));
});

test("a color that is not a classic wears the nearest #153 color for a build before the saucer look", () => {
  const base = fromOld({ hull: "classic", paint: "silver", lights: "lemon", dome: "clear", trim: "plain" });
  const old = (over) => nearestOldSaucer({ ...base, ...over });
  assert.equal(old({ paint: hueByte(16, 2) }).paint, "cobalt", "a blue paint");
  assert.equal(old({ paint: 199 }).paint, "snow", "the palest grey");
  assert.equal(old({ lightColor: hueByte(13, 3) }).lights, "cyan");
  assert.equal(old({ lightColor: hueByte(6, 3) }).lights, "lemon");
  assert.equal(old({ domeTint: hueByte(1, 5) }).dome, "rose" , "a pale red tint");
  for (const b of [0, 77, 150, 191, 192, 199]) assert.notEqual(old({ lightColor: b }).lights, "rainbow", "the rainbow is only ever chosen as a classic");
  assert.equal(old({ lightColor: CLASSIC + 5 }).lights, "rainbow");
});

test("encode and decode are each other's inverse for every saucer the maker can make", () => {
  const rand = seeded(11);
  const base = { hull: "classic", paint: "silver", lights: "lemon", dome: "clear", trim: "plain" };
  let look = fromOld(base);
  for (let i = 0; i < 1000; i++) {
    look = randomize(look, new Set(), rand);
    assert.deepEqual(decode(encode(look), base), look);
    assert.equal(encode(look).length, 13);
  }
});

test("a random saucer is always valid: every shape names an option and every color a color of its role", () => {
  const rand = seeded(23);
  let look = fromOld(ALL_OLD[1234]);
  for (let i = 0; i < 2000; i++) {
    look = randomize(look, new Set(), rand);
    for (const slot of SAUCER_SHAPE_SLOTS) assert.ok(SAUCER_SHAPES[slot].some((x) => x.id === look[slot]), `${slot}: ${look[slot]}`);
    for (const slot of SAUCER_COLOR_SLOTS) assert.ok(validColor(saucerRole(slot), look[slot]), `${slot}: ${look[slot]}`);
    assert.deepEqual(Object.keys(look).sort(), [...SAUCER_SLOTS].sort());
    assert.ok(Object.values(nearestOldSaucer(look)).every((v) => typeof v === "string"));
  }
});

test("randomize keeps every locked part, shape and color, and never gives the same saucer back", () => {
  const rand = seeded(3);
  const keys = SAUCER_PARTS.map((p) => p.key);
  let look = fromOld(ALL_OLD[777]);
  for (let i = 0; i < 1500; i++) {
    const locked = new Set(keys.filter(() => rand() < 0.4));
    if (locked.size === keys.length) locked.delete(keys[i % keys.length]);
    const next = randomize(look, locked, rand);
    assert.notDeepEqual(next, look, `draw ${i} changed nothing`);
    for (const p of SAUCER_PARTS) {
      if (!locked.has(p.key)) continue;
      for (const slot of [...p.shapes, ...(p.color ? [p.color] : [])]) assert.equal(next[slot], look[slot], `${p.key} is kept`);
    }
    look = next;
  }
});

test("randomize changes the saucer even when the dice land on it again, and with every part kept it has nothing to change", () => {
  const same = () => 0;
  const first = randomize(fromOld(ALL_OLD[0]), new Set(), same);
  assert.notDeepEqual(randomize(first, new Set(), same), first);
  assert.notDeepEqual(randomize(first, new Set(), () => 0.9999999999), first);
  const only = new Set(SAUCER_PARTS.map((p) => p.key).filter((k) => k !== "rim"));
  assert.notDeepEqual(randomize(first, only, same), first);
  const look = fromOld(ALL_OLD[0]);
  assert.equal(randomize(look, new Set(SAUCER_PARTS.map((p) => p.key)), Math.random), look);
});

test("randomize leaves the trail, the pattern and the decal off about half the time, and in time draws every option", () => {
  const rand = seeded(5);
  const seen = Object.fromEntries(SAUCER_SHAPE_SLOTS.map((s) => [s, new Set()]));
  const off = { trail: 0, pattern: 0, decal: 0 };
  let look = fromOld(ALL_OLD[0]);
  const n = 4000;
  for (let i = 0; i < n; i++) {
    look = randomize(look, new Set(), rand);
    for (const s of SAUCER_SHAPE_SLOTS) seen[s].add(look[s]);
    for (const s of Object.keys(off)) if (look[s] === "none") off[s]++;
  }
  for (const s of SAUCER_SHAPE_SLOTS) assert.equal(seen[s].size, SAUCER_SHAPES[s].length, s);
  for (const [s, count] of Object.entries(off)) assert.ok(count / n > 0.4 && count / n < 0.7, `${s} off ${count / n}`);
});

test("a tile shows the option on your saucer and leaves the saucer alone", () => {
  const base = fromOld(ALL_OLD[1500]);
  const tile = tileLook(base, "trail", "comet");
  assert.equal(tile.trail, "comet");
  assert.deepEqual({ ...tile, trail: base.trail }, base);
  assert.equal(base.trail, "none");
});

test("the saucer in words names every part worn, and nothing it does not wear", () => {
  assert.equal(describeSaucer(fromOld({ hull: "classic", paint: "cobalt", lights: "rainbow", dome: "clear", trim: "stars" })), "Cobalt classic saucer, clear bubble dome, rainbow chasers, stars decal");
  assert.equal(describeSaucer(fromOld({ hull: "flat", paint: "silver", lights: "lemon", dome: "open", trim: "plain" })), "Silver flat disc saucer, open top, lemon chasers");
  const worn = { ...fromOld(ALL_OLD[0]), hull: "teacup", rim: "studs", lights: "none", trail: "notes", pattern: "waves", decal: "moon", paint: hueByte(0, 3), domeTint: 195 };
  assert.equal(describeSaucer(worn), "Red, clear teacup saucer, grey, clear bubble dome, studs rim, notes trail, waves, moon decal");
});

test("a saucer look from a newer build keeps what this build knows", () => {
  const saucer = { hull: "ringed", paint: "cherry", lights: "cyan", dome: "violet", trim: "checks" };
  const look = decode([9, 5, 5, 4, 9, 6, 7, 250, 196, 205, 100, 192, 200, 9, 9, 9], saucer);
  assert.equal(look.hull, "orb");
  assert.equal(look.paint, CLASSIC + 6, "a byte that names no color keeps the base's");
  assert.equal(look.domeTint, 196);
  assert.equal(look.decal, "moon");
  assert.equal(parse(new Array(65).fill(0), saucer), null);
  assert.ok(parse(new Array(64).fill(255), saucer));
});
