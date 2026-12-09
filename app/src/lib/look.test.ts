// Run with `npm test` (node --test). Node strips the types, so this file uses only TypeScript
// syntax Node can erase (no enum or namespace) and imports with the .ts extension.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DEFAULT_AVATAR, OPTIONS } from "./avatar.ts";
import {
  CLASSIC, COLOR_SLOTS, INK, PARTS, SHAPES, SHAPE_SLOTS, SLOTS,
  classics, color, contrast, decode, describe, encode, fromOld, hueByte, inkOn, ladderOf, nearestOld, nearestTone,
  GONE_COLOR, memberColor, palette, parse, randomize, tileLook, tone, validColor,
} from "./look.ts";

const CASES = JSON.parse(readFileSync(new URL("./look.cases.json", import.meta.url), "utf8"));

function seeded(seed) {
  let x = seed >>> 0 || 1;
  return () => {
    x ^= x << 13; x >>>= 0;
    x ^= x >>> 17;
    x ^= x << 5; x >>>= 0;
    return x / 2 ** 32;
  };
}

const OLD_FEATURES = Object.keys(OPTIONS);
function randomAvatar(rand) {
  const a = {};
  for (const f of OLD_FEATURES) a[f] = OPTIONS[f][Math.floor(rand() * OPTIONS[f].length)];
  return a;
}

test("the slots are the contract's, in its order, with its option counts", () => {
  assert.deepEqual([...SLOTS], CASES.slots.map((s) => s.key));
  assert.equal(CASES.slots.length, 19);
  for (const s of CASES.slots) {
    if (s.kind === "shape") {
      assert.ok(SHAPE_SLOTS.includes(s.key), s.key);
      assert.equal(SHAPES[s.key].length, s.count, s.key);
    } else {
      assert.ok(COLOR_SLOTS.includes(s.key), s.key);
      assert.equal(classics(s.key).length, s.classics, s.key);
    }
  }
});

test("fromOld matches every case in look.cases.json", () => {
  for (const c of CASES.fromOld) assert.deepEqual(encode(fromOld(c.avatar)), c.want);
});

test("parse matches every case in look.cases.json", () => {
  for (const c of CASES.parse) {
    const got = parse(c.bytes, c.avatar);
    assert.deepEqual(got && encode(got), c.want, c.why);
  }
  assert.equal(CASES.maxBytes, 64);
});

test("a refused look draws as the member's own nearest old alien", () => {
  const c = CASES.parse.at(-1);
  assert.deepEqual(encode(decode(c.bytes, c.avatar)), encode(fromOld(c.avatar)));
  for (const none of [undefined, null, {}, "0,1"]) {
    assert.deepEqual(encode(decode(none, c.avatar)), encode(fromOld(c.avatar)));
  }
});

test("every list starts with 0.4.0's options in wire order, and each new one names an old stand-in", () => {
  for (const slot of OLD_FEATURES.filter((f) => f !== "skin" && f !== "backdrop")) {
    const ids = SHAPES[slot].map((o) => o.id);
    assert.deepEqual(ids.slice(0, OPTIONS[slot].length), [...OPTIONS[slot]], slot);
    SHAPES[slot].forEach((o, i) => {
      if (i < OPTIONS[slot].length) assert.equal(o.old, undefined, `${slot}.${o.id}`);
      else assert.ok(OPTIONS[slot].includes(o.old), `${slot}.${o.id} stands in as ${o.old}`);
    });
  }
  for (const slot of ["skin", "backdrop"]) assert.deepEqual(classics(slot).map((k) => k.id), [...OPTIONS[slot]], slot);
  for (const slot of SHAPE_SLOTS) {
    assert.equal(new Set(SHAPES[slot].map((o) => o.id)).size, SHAPES[slot].length, `${slot} ids are unique`);
    for (const o of SHAPES[slot]) assert.ok(o.label.length > 0, `${slot}.${o.id}`);
  }
});

test("every part is a lock over its shapes and its color, and the parts cover every slot once", () => {
  const seen = PARTS.flatMap((p) => [...p.shapes, ...(p.color ? [p.color] : [])]);
  assert.deepEqual([...seen].sort(), [...SLOTS].sort());
  assert.equal(new Set(PARTS.map((p) => p.key)).size, PARTS.length);
});

test("random 0.4.0 aliens come back exactly through the look and the nearest-old rule", () => {
  const rand = seeded(7);
  for (let i = 0; i < 2000; i++) {
    const a = randomAvatar(rand);
    assert.deepEqual(nearestOld(decode(encode(fromOld(a)), a)), a, JSON.stringify(a));
  }
});

test("every body color keeps ink readable at 4.5:1, and is light enough to stand out from a dark background", () => {
  for (const role of COLOR_SLOTS) {
    if (ladderOf(role) !== "body") continue;
    for (let b = 0; b < CLASSIC; b++) {
      const { hex } = color(role, b);
      assert.ok(contrast(INK, hex) >= 4.5, `${role} ${b} ${hex}: ${contrast(INK, hex).toFixed(2)}`);
      assert.ok(contrast(hex, "#0b0d12") >= 3, `${role} ${b} ${hex} on the dark room`);
    }
    for (const k of classics(role)) if (k.v.startsWith("#")) assert.ok(contrast(INK, k.v) >= 4.5, `${role} ${k.id}`);
  }
});

test("every skin on every background: the skin or the outline stands out at 3:1", () => {
  const hexes = (role) => [...Array.from({ length: CLASSIC }, (_, b) => color(role, b).hex), ...classics(role).map((k) => k.v)];
  for (const skin of hexes("skin")) {
    for (const bg of hexes("backdrop")) {
      const best = Math.max(contrast(skin, bg), contrast(INK, bg));
      assert.ok(best >= 3, `${skin} on ${bg}: ${best.toFixed(2)}`);
    }
  }
});

test("a color byte names a hue and a tone, a grey, a classic, or nothing", () => {
  assert.equal(color("skin", hueByte(0, 0)).name, "Red, deep");
  assert.equal(color("skin", hueByte(13, 3)).name, "Cyan, clear");
  assert.equal(color("skin", 192).name, "Grey, deep");
  assert.equal(color("backdrop", 199).name, "Grey, mist");
  assert.equal(color("backdrop", hueByte(18, 1)).name, "Violet, night");
  assert.equal(color("skin", 211).name, "Silver");
  assert.equal(color("hatColor", 200).name, "Natural");
  assert.ok(validColor("skin", 211) && !validColor("skin", 212) && !validColor("hatColor", 201));
  assert.ok(!validColor("skin", 256) && !validColor("skin", -1) && !validColor("skin", 1.5));
  assert.equal(color("skin", 255).byte, CLASSIC);
  for (const role of COLOR_SLOTS) for (let b = 0; b < CLASSIC; b++) assert.match(color(role, b).hex, /^#[0-9a-f]{6}$/);
});

test("the tones of a ladder step from dark to light in the order its words say", () => {
  for (let h = 0; h < 24; h++) {
    for (let t = 1; t < 8; t++) assert.ok(contrast(tone("body", h, t), "#000000") >= contrast(tone("body", h, t - 1), "#000000") - 1e-9, `body ${h} ${t}`);
  }
  for (let h = 0; h < 24; h++) for (let t = 0; t < 4; t++) assert.ok(contrast(tone("sky", h, t), "#000000") < contrast(tone("sky", h, 4 + t), "#000000"));
});

test("the sliders rest at the nearest hue and tone of a classic", () => {
  const [h, t] = nearestTone("skin", "#a3e635");
  assert.ok(h >= 6 && h <= 9, `lime sits near the greens: ${h}`);
  assert.ok(t >= 0 && t <= 7);
  assert.deepEqual(nearestTone("skin", tone("body", 5, 4)), [5, 4]);
});

test("a hue or a grey wears the nearest classic for a 0.4.0 friend", () => {
  const look = { ...fromOld(DEFAULT_AVATAR), skin: hueByte(8, 2), backdrop: hueByte(19, 0), head: "heart", mouth: "laugh", top: "springs", extra: "gem" };
  const old = nearestOld(look);
  assert.equal(old.head, "round");
  assert.equal(old.mouth, "grin");
  assert.equal(old.top, "antennae");
  assert.equal(old.extra, "plain");
  assert.ok(OPTIONS.skin.includes(old.skin) && OPTIONS.backdrop.includes(old.backdrop));
  assert.equal(old.skin, "lime");
  assert.equal(old.backdrop, "night", "the darkest purple is nearest to night");
  for (const [i, id] of OPTIONS.skin.entries()) assert.equal(nearestOld({ ...look, skin: CLASSIC + i }).skin, id);
});

test("encode and decode are each other's inverse for every look the maker can make", () => {
  const rand = seeded(11);
  let look = fromOld(DEFAULT_AVATAR);
  for (let i = 0; i < 500; i++) {
    look = randomize(look, new Set(), rand);
    assert.deepEqual(decode(encode(look), DEFAULT_AVATAR), look);
    assert.equal(encode(look).length, 19);
  }
});

test("randomize keeps every locked part, and never gives the same look back", () => {
  const rand = seeded(3);
  const keys = PARTS.map((p) => p.key);
  let look = fromOld(DEFAULT_AVATAR);
  for (let i = 0; i < 1500; i++) {
    const locked = new Set(keys.filter(() => rand() < 0.4));
    if (locked.size === keys.length) locked.delete(keys[i % keys.length]);
    const next = randomize(look, locked, rand);
    assert.notDeepEqual(next, look, `draw ${i} changed nothing`);
    for (const p of PARTS) {
      if (!locked.has(p.key)) continue;
      for (const slot of [...p.shapes, ...(p.color ? [p.color] : [])]) assert.equal(next[slot], look[slot], `${p.key} is kept`);
    }
    assert.deepEqual(decode(encode(next), DEFAULT_AVATAR), next, "a drawn look is valid");
    look = next;
  }
});

test("randomize changes the look even when the dice land on it again", () => {
  const same = () => 0;
  const first = randomize(fromOld(DEFAULT_AVATAR), new Set(), same);
  assert.notDeepEqual(randomize(first, new Set(), same), first);
  assert.notDeepEqual(randomize(first, new Set(), () => 0.9999999999), first);
  const locked = new Set(PARTS.map((p) => p.key).filter((k) => k !== "mouth"));
  assert.notDeepEqual(randomize(first, locked, same), first);
});

test("with every part kept, randomize has nothing to change", () => {
  const look = fromOld(DEFAULT_AVATAR);
  assert.equal(randomize(look, new Set(PARTS.map((p) => p.key)), Math.random), look);
});

test("randomize wears hats, glasses, necks and patterns only sometimes, and in time draws every option", () => {
  const rand = seeded(5);
  const seen = Object.fromEntries(SHAPE_SLOTS.map((s) => [s, new Set()]));
  const wearing = { hat: 0, glasses: 0, neck: 0, pattern: 0 };
  let look = fromOld(DEFAULT_AVATAR);
  const n = 4000;
  for (let i = 0; i < n; i++) {
    look = randomize(look, new Set(), rand);
    for (const s of SHAPE_SLOTS) seen[s].add(look[s]);
    for (const s of Object.keys(wearing)) if (look[s] !== "none") wearing[s]++;
  }
  for (const s of SHAPE_SLOTS) assert.equal(seen[s].size, SHAPES[s].length, s);
  for (const [s, count] of Object.entries(wearing)) assert.ok(count / n > 0.3 && count / n < 0.7, `${s} worn ${count / n}`);
});

test("a tile shows the option on your alien, with what would hide it stepped aside", () => {
  const base = { ...fromOld(DEFAULT_AVATAR), eyes: "one", hat: "beanie", glasses: "round" };
  assert.equal(tileLook(base, "look", "cat").eyes, "two");
  assert.equal(tileLook(base, "look", "cat").glasses, "none");
  assert.equal(tileLook(base, "top", "horns").hat, "none");
  assert.equal(tileLook(base, "mouth", "cat").hat, "beanie");
  assert.equal(tileLook(base, "mouth", "cat").mouth, "cat");
  assert.equal(base.mouth, "smile", "the look itself is not changed");
});

test("the palette resolves each color byte, with the part's own color left to the drawing", () => {
  const plain = palette(fromOld(DEFAULT_AVATAR));
  assert.equal(plain.skin, "#a3e635");
  assert.equal(plain.backdrop, "#1e1b4b");
  assert.deepEqual([plain.top, plain.eye, plain.hat, plain.neck], [null, null, null, null]);
  assert.equal(plain.glasses, "#f1f5f9");
  assert.ok(contrast(plain.pattern, plain.skin) > 1.1 && contrast(plain.pattern, plain.skin) < 3, "a skin shade, not another color");
  const mine = palette({ ...fromOld(DEFAULT_AVATAR), hatColor: hueByte(3, 2), patternColor: 193, glassesColor: hueByte(0, 0) });
  assert.equal(mine.hat, tone("body", 3, 2));
  assert.equal(mine.pattern, tone("body", -1, 1));
  assert.equal(mine.glasses, tone("body", 0, 0));
  const lemon = palette({ ...fromOld(DEFAULT_AVATAR), skin: hueByte(5, 0) });
  assert.ok(contrast(INK, lemon.pattern) >= 4.5);
});

test("a swatch's check mark picks the color that reads on it", () => {
  for (let b = 0; b < CLASSIC; b++) {
    const { hex } = color("skin", b);
    assert.ok(contrast(inkOn(hex), hex) >= 4.5, `mark on ${hex}`);
  }
  assert.equal(inkOn("#ffffff"), INK);
  assert.equal(inkOn("#000000"), "#ffffff");
});

test("contrast is WCAG's ratio", () => {
  assert.equal(contrast("#000000", "#ffffff"), 21);
  assert.equal(contrast("#777777", "#777777"), 1);
  assert.ok(Math.abs(contrast("#767676", "#ffffff") - 4.54) < 0.01);
});

test("the description names every part worn, and nothing it does not wear", () => {
  assert.equal(describe(fromOld(DEFAULT_AVATAR)), "Lime alien, round head, two googly eyes, smile, two antennae, night background");
  const odd = { head: "bean", eyes: "one", look: "spiral", mouth: "fangs", top: "bare", extra: "horn", skin: "orchid", backdrop: "deep" };
  assert.equal(describe(fromOld(odd)), "Orchid alien, bean head, one dizzy eye, fangs, horn, deep sea background");
  const worn = { ...fromOld(DEFAULT_AVATAR), hat: "wizard", glasses: "star", neck: "bell", pattern: "polka", skin: hueByte(0, 3), backdrop: 195 };
  assert.equal(describe(worn), "Red, clear alien, round head, two googly eyes, smile, two antennae, polka dots, wizard hat, star, bell collar, grey, twilight background");
});

test("a look from a newer build keeps what this build knows", () => {
  const avatar = { ...DEFAULT_AVATAR, head: "egg" };
  const look = decode([13, 5, 11, 13, 13, 9, 7, 11, 8, 5, 4, 250, 0, 192, 199, 104, 57, 3, 200, 9, 9, 9], avatar);
  assert.equal(look.head, "drop");
  assert.equal(look.skin, CLASSIC, "a byte that names no color keeps the base's");
  assert.equal(look.sky, "bubbles");
  assert.equal(look.neckColor, 200);
});

test("memberColor: the skin a member's look draws, grey for one who left or is not listed", () => {
  const coral = { ...DEFAULT_AVATAR, skin: "coral" };
  const worn = encode({ ...fromOld(DEFAULT_AVATAR), skin: hueByte(16, 3) });
  const view = { members: [{ idx: 1, avatar: coral, look: [] }, { idx: 2, avatar: DEFAULT_AVATAR, look: worn }, { idx: 3, avatar: "junk", look: "junk" }] };
  assert.equal(memberColor(view, 1), palette(fromOld(coral)).skin, "no look bytes: the avatar's own skin");
  assert.equal(memberColor(view, 2), color("skin", hueByte(16, 3)).hex, "the look's skin, not the avatar's");
  assert.notEqual(memberColor(view, 2), palette(fromOld(DEFAULT_AVATAR)).skin);
  assert.equal(memberColor(view, 3), palette(fromOld(DEFAULT_AVATAR)).skin, "an alien the app cannot read falls back to the default");
  for (const [v, m] of [[view, 9], [view, null], [null, 2]] as const) assert.equal(memberColor(v, m), GONE_COLOR);
});
