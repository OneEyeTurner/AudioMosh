// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  BACKDROP_RGB, DEFAULT_AVATAR, FEATURE_LABEL, INK, LABELS, OPTIONS, SKIN_RGB,
  contrast, describe, eyeSpots, inkOn, memberColor, GONE_COLOR, position, reroll, safe, spiral, step,
} from "./avatar.ts";

// The enums in `mosh-core`, read from the source: `feature! { /// doc  Name { A, B, ... } }`.
const RUST = readFileSync(new URL("../../../crates/mosh-core/src/avatar.rs", import.meta.url), "utf8");
const camel = (s) => s[0].toLowerCase() + s.slice(1);
const ENUMS = Object.fromEntries(
  [...RUST.matchAll(/feature! \{\s*(?:\/\/\/[^\n]*\n\s*)*([A-Z][A-Za-z]*)\s*\{([^}]*)\}\s*\}/g)].map((m) => [
    m[1],
    m[2].split(",").map((v) => v.trim()).filter(Boolean).map(camel),
  ]),
);
// The struct's fields, in wire order, and the enum each holds.
const FIELDS = [...RUST.match(/pub struct Avatar \{([^}]*)\}/)[1].matchAll(/pub ([a-z]+): ([A-Z][A-Za-z]*),/g)].map((m) => [m[1], m[2]]);

test("the options match mosh-core's enums, field by field and in wire order", () => {
  assert.equal(FIELDS.length, 8);
  assert.deepEqual(Object.keys(OPTIONS), FIELDS.map(([field]) => field));
  for (const [field, enumName] of FIELDS) {
    assert.deepEqual([...OPTIONS[field]], ENUMS[enumName], field);
  }
});

test("the default alien is mosh-core's default", () => {
  const body = RUST.match(/fn default\(\) -> Avatar \{\s*Avatar \{([^}]*)\}/)[1];
  const rust = Object.fromEntries([...body.matchAll(/([a-z]+): [A-Z][A-Za-z]*::([A-Z][A-Za-z]*),/g)].map((m) => [m[1], camel(m[2])]));
  assert.deepEqual(DEFAULT_AVATAR, rust);
});

const FEATURES = Object.keys(OPTIONS);

// A seeded stand-in for Math.random, so a failure names the draw that caused it.
function seeded(seed) {
  let x = seed >>> 0 || 1;
  return () => {
    x ^= x << 13; x >>>= 0;
    x ^= x >>> 17;
    x ^= x << 5; x >>>= 0;
    return x / 2 ** 32;
  };
}

test("every option has a name, a colour where it needs one, and every feature a label", () => {
  for (const f of FEATURES) {
    assert.ok(FEATURE_LABEL[f], f);
    assert.deepEqual(Object.keys(LABELS[f]), [...OPTIONS[f]], f);
    for (const o of OPTIONS[f]) assert.ok(LABELS[f][o].length > 0, `${f}.${o}`);
  }
  assert.deepEqual(Object.keys(SKIN_RGB), [...OPTIONS.skin]);
  assert.deepEqual(Object.keys(BACKDROP_RGB), [...OPTIONS.backdrop]);
  for (const hex of [...Object.values(SKIN_RGB), ...Object.values(BACKDROP_RGB), INK]) assert.match(hex, /^#[0-9a-f]{6}$/);
});

test("the face reads on every skin, and every head stands out from every background", () => {
  for (const [skin, s] of Object.entries(SKIN_RGB)) {
    // Eyes, mouth and outline are ink on skin: text contrast.
    assert.ok(contrast(INK, s) >= 4.5, `ink on ${skin}: ${contrast(INK, s).toFixed(2)}`);
    for (const [bg, b] of Object.entries(BACKDROP_RGB)) {
      // The head is skin with an ink outline: one of the two must stand out, as a large shape.
      const best = Math.max(contrast(s, b), contrast(INK, b));
      assert.ok(best >= 3, `${skin} on ${bg}: ${best.toFixed(2)}`);
    }
  }
});

test("a swatch's check mark picks the colour that reads on it", () => {
  for (const hex of [...Object.values(SKIN_RGB), ...Object.values(BACKDROP_RGB)]) {
    assert.ok(contrast(inkOn(hex), hex) >= 4.5, `mark on ${hex}`);
  }
  assert.equal(inkOn("#ffffff"), INK);
  assert.equal(inkOn("#000000"), "#ffffff");
});

test("contrast is WCAG's ratio", () => {
  assert.equal(contrast("#000000", "#ffffff"), 21);
  assert.equal(contrast("#ffffff", "#000000"), 21);
  assert.equal(contrast("#777777", "#777777"), 1);
  assert.ok(Math.abs(contrast("#767676", "#ffffff") - 4.54) < 0.01);
});

test("stepping walks every option of a feature and wraps both ways", () => {
  for (const f of FEATURES) {
    const all = OPTIONS[f];
    let a = DEFAULT_AVATAR;
    const seen = [];
    for (let i = 0; i < all.length; i++) {
      seen.push(a[f]);
      const next = step(a, f, 1);
      // Only the stepped feature changes.
      for (const g of FEATURES) if (g !== f) assert.equal(next[g], a[g]);
      assert.equal(step(next, f, -1)[f], a[f]);
      a = next;
    }
    assert.equal(a[f], DEFAULT_AVATAR[f], `${f} wraps back to where it started`);
    assert.deepEqual([...seen].sort(), [...all].sort(), f);
  }
  const first = { ...DEFAULT_AVATAR, head: OPTIONS.head[0] };
  assert.equal(step(first, "head", -1).head, OPTIONS.head.at(-1));
});

test("the position reads as one of how many", () => {
  assert.equal(position(DEFAULT_AVATAR, "head"), "1 of 6");
  assert.equal(position({ ...DEFAULT_AVATAR, skin: "silver" }, "skin"), "12 of 12");
  assert.equal(position(DEFAULT_AVATAR, "eyes"), "2 of 4");
});

test("randomize always changes the alien, and in time draws every option", () => {
  const rand = seeded(7);
  const seen = Object.fromEntries(FEATURES.map((f) => [f, new Set()]));
  let a = DEFAULT_AVATAR;
  for (let i = 0; i < 2000; i++) {
    const next = reroll(a, rand);
    assert.deepEqual(safe(next), next, "a drawn alien is valid");
    assert.notDeepEqual(next, a, `draw ${i} changed nothing`);
    for (const f of FEATURES) seen[f].add(next[f]);
    a = next;
  }
  for (const f of FEATURES) assert.equal(seen[f].size, OPTIONS[f].length, f);
});

test("randomize changes the alien even when the dice land on it again", () => {
  // A die that always shows 0 draws the first option of every feature.
  const firsts = Object.fromEntries(FEATURES.map((f) => [f, OPTIONS[f][0]]));
  const next = reroll(firsts, () => 0);
  assert.notDeepEqual(next, firsts);
  assert.equal(next.skin, OPTIONS.skin[1]);
  // A die that shows its top edge still lands on an option.
  assert.deepEqual(safe(reroll(DEFAULT_AVATAR, () => 0.9999999999)), reroll(DEFAULT_AVATAR, () => 0.9999999999));
});

test("an option the app does not know draws as the default, field by field", () => {
  assert.deepEqual(safe(undefined), DEFAULT_AVATAR);
  assert.deepEqual(safe(null), DEFAULT_AVATAR);
  assert.deepEqual(safe("lime"), DEFAULT_AVATAR);
  assert.deepEqual(safe({}), DEFAULT_AVATAR);
  const mixed = { ...DEFAULT_AVATAR, head: "bean", skin: "https://example.com/a.png", eyes: 3, backdrop: "../../etc" };
  assert.deepEqual(safe(mixed), { ...DEFAULT_AVATAR, head: "bean" });
  const full = { head: "square", eyes: "four", look: "spiral", mouth: "zigzag", top: "fins", extra: "horn", skin: "silver", backdrop: "sand" };
  assert.deepEqual(safe(full), full);
  // Inherited names are not options.
  assert.deepEqual(safe({ ...DEFAULT_AVATAR, head: "toString" }), DEFAULT_AVATAR);
});

test("the description names every feature a screen reader needs", () => {
  assert.equal(describe(DEFAULT_AVATAR), "Lime alien, round head, two googly eyes, smile, two antennae, night background");
  const odd = { head: "bean", eyes: "one", look: "spiral", mouth: "fangs", top: "bare", extra: "horn", skin: "orchid", backdrop: "deep" };
  assert.equal(describe(odd), "Orchid alien, bean head, one dizzy eye, fangs, horn, deep sea background");
});

test("the eyes fit the picture and do not overlap", () => {
  for (const e of OPTIONS.eyes) {
    const spots = eyeSpots(e);
    assert.equal(spots.length, OPTIONS.eyes.indexOf(e) + 1, e);
    for (const s of spots) assert.ok(s.x - s.r >= 14 && s.x + s.r <= 86 && s.y - s.r >= 30 && s.y + s.r <= 66, `${e} ${JSON.stringify(s)}`);
    for (let i = 0; i < spots.length; i++) {
      for (let j = i + 1; j < spots.length; j++) {
        const [a, b] = [spots[i], spots[j]];
        assert.ok(Math.hypot(a.x - b.x, a.y - b.y) > a.r + b.r, `${e} eyes ${i} and ${j} overlap`);
      }
    }
  }
});

test("a dizzy eye's spiral starts in the middle and stays inside its radius", () => {
  const d = spiral(50, 50, 8);
  assert.match(d, /^M50\.00 50\.00( L-?[0-9.]+ -?[0-9.]+){40}$/);
  for (const [, x, y] of d.matchAll(/(-?[0-9.]+) (-?[0-9.]+)/g)) assert.ok(Math.hypot(x - 50, y - 50) <= 8.01);
});

test("memberColor: a member's skin, grey for one who left or is not listed", () => {
  const view = { members: [{ idx: 2, avatar: { ...DEFAULT_AVATAR, skin: "coral" } }, { idx: 3, avatar: "junk" }] };
  assert.equal(memberColor(view, 2), SKIN_RGB.coral);
  assert.equal(memberColor(view, 3), SKIN_RGB[DEFAULT_AVATAR.skin], "an alien the app cannot read falls back to the default");
  assert.equal(memberColor(view, 9), GONE_COLOR);
  assert.equal(memberColor(view, null), GONE_COLOR);
  assert.equal(memberColor(null, 2), GONE_COLOR);
});
