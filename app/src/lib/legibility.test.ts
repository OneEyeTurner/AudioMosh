// Run with `npm test` (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { CLASSIC, GREY_FIRST, INK, classics, color, contrast, fromOld, hueByte, validColor } from "./look.ts";
import { DEFAULT_AVATAR } from "./avatar.ts";
import { ROOM, badges, ratioText, skinTag, tagColor } from "./legibility.ts";

const APP_CSS = readFileSync(new URL("../app.css", import.meta.url), "utf8");

/** The bytes a skin can be: every hue and tone, the greys, and the classics. */
const SKIN_BYTES = [...Array.from({ length: GREY_FIRST + 8 }, (_, i) => i), ...classics("skin").map((_, i) => CLASSIC + i)];
const ALIEN = fromOld(DEFAULT_AVATAR);

/** The value `--name` has in the first rule of `app.css` that opens with `selector`. */
function cssVar(selector, name) {
  const at = APP_CSS.indexOf(`${selector} {`);
  assert.ok(at >= 0, selector);
  const body = APP_CSS.slice(at, APP_CSS.indexOf("}", at));
  const m = body.match(new RegExp(`${name}:\\s*(#[0-9a-fA-F]{6})`));
  assert.ok(m, `${name} in ${selector}`);
  return m[1].toLowerCase();
}

test("the room's grounds are the ones app.css paints", () => {
  assert.deepEqual(ROOM.dark, { bg: cssVar(":root", "--bg"), surface: cssVar(":root", "--surface") });
  assert.deepEqual(ROOM.light, { bg: cssVar(':root[data-theme="light"]', "--bg"), surface: cssVar(':root[data-theme="light"]', "--surface") });
});

test("every skin makes a name tag that reads on both grounds of both themes", () => {
  const worst = { dark: Infinity, light: Infinity };
  for (const byte of SKIN_BYTES) {
    const skin = color("skin", byte).hex;
    for (const theme of ["dark", "light"]) {
      const tag = tagColor(skin, theme);
      for (const ground of Object.values(ROOM[theme])) {
        const ratio = contrast(tag, ground);
        assert.ok(ratio >= 3, `skin byte ${byte} (${skin}) as ${tag} on ${ground} in the ${theme} theme: ${ratio.toFixed(2)}`);
        worst[theme] = Math.min(worst[theme], ratio);
      }
    }
  }
  console.log(`name tag contrast, lowest over ${SKIN_BYTES.length} skins: ${worst.dark.toFixed(2)}:1 dark, ${worst.light.toFixed(2)}:1 light`);
});

test("a skin that reads on the room is kept as it is, and one that does not keeps its hue", () => {
  assert.equal(tagColor("#a3e635", "dark"), "#a3e635", "lime reads on the dark room");
  const pale = color("skin", hueByte(14, 7)).hex;
  assert.ok(contrast(pale, ROOM.light.bg) < 3, "a pale sky skin does not read on the light room");
  const tag = tagColor(pale, "light");
  assert.notEqual(tag, pale);
  assert.ok(contrast(tag, ROOM.light.bg) >= 3);
  const hue = (hex) => {
    const [r, g, b] = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);
    const max = Math.max(r, g, b);
    const d = max - Math.min(r, g, b);
    const h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
    return (h * 60 + 360) % 360;
  };
  const apart = Math.abs(hue(tag) - hue(pale));
  assert.ok(Math.min(apart, 360 - apart) < 15, `hue ${hue(pale).toFixed(0)} became ${hue(tag).toFixed(0)}`);
});

test("skinTag is the tag of the skin a look wears", () => {
  const look = { ...ALIEN, skin: hueByte(14, 7) };
  assert.equal(skinTag(look, "light"), tagColor(color("skin", look.skin).hex, "light"));
});

test("a skin's badges: the face, its background, and a tag in each theme", () => {
  const b = badges("skin", hueByte(8, 3), ALIEN);
  assert.deepEqual(b.map((x) => x.label), ["Face on skin", "On its background", "Name tag, dark", "Name tag, light"]);
  assert.deepEqual(b.map((x) => x.min), [4.5, 3, 3, 3]);
  for (const x of b) assert.equal(x.ok, x.ratio >= x.min);
  for (const byte of SKIN_BYTES) {
    const [face, , dark, light] = badges("skin", byte, ALIEN);
    assert.ok(face.ok, `ink reads on skin byte ${byte}: ${face.ratio.toFixed(2)}`);
    assert.ok(dark.ok && light.ok, `skin byte ${byte} has a tag in each theme`);
  }
});

test("a skin that vanishes into its background says so", () => {
  const night = { ...ALIEN, backdrop: CLASSIC };
  assert.equal(color("backdrop", night.backdrop).name, "Night");
  const dark = badges("skin", color("skin", hueByte(0, 0)).byte, night);
  assert.equal(dark[1].ok, true, "ink or skin always shows on this one");
  // A backdrop that is nearly the skin's own color, with the ink close to it too.
  const skin = hueByte(8, 0);
  const skinHex = color("skin", skin).hex;
  const bad = badges("backdrop", hueByte(8, 0), { ...ALIEN, skin }).find((x) => x.label === "Your alien on it");
  assert.equal(bad.ok, Math.max(contrast(skinHex, color("backdrop", hueByte(8, 0)).hex), contrast(INK, color("backdrop", hueByte(8, 0)).hex)) >= 3);
});

test("a backdrop's badge is the alien on it", () => {
  const [b, ...rest] = badges("backdrop", CLASSIC + 1, ALIEN);
  assert.equal(b.label, "Your alien on it");
  assert.equal(b.min, 3);
  assert.equal(rest.length, 0);
  assert.equal(b.ratio, Math.max(contrast(color("skin", ALIEN.skin).hex, color("backdrop", CLASSIC + 1).hex), contrast(INK, color("backdrop", CLASSIC + 1).hex)));
});

test("a saucer's paint is checked in a dark room and a light one", () => {
  const b = badges("saucer.paint", CLASSIC + 9, ALIEN);
  assert.deepEqual(b.map((x) => x.label), ["Saucer, dark room", "Saucer, light room"]);
  assert.deepEqual(b.map((x) => x.min), [3, 3]);
  assert.ok(b.every((x) => x.ok), "snow paint shows by its outline on the light room, and by itself on the dark");
});

test("any other color of the alien keeps the outline readable, and a word has nothing to measure", () => {
  const [b] = badges("hatColor", hueByte(3, 2), ALIEN);
  assert.equal(b.label, "Outline on it");
  assert.equal(b.min, 4.5);
  assert.ok(b.ok);
  assert.deepEqual(badges("hatColor", CLASSIC, ALIEN), [], "Natural is the part's own color");
  assert.deepEqual(badges("saucer.lightColor", CLASSIC + 5, ALIEN), [], "the rainbow is not one color");
  assert.deepEqual(badges("saucer.trailColor", hueByte(2, 2), ALIEN), []);
});

test("every byte of every color with a hex gets badges whose verdict is the ratio against the minimum", () => {
  for (const role of ["skin", "backdrop", "eyeColor", "topColor", "hatColor", "saucer.paint"]) {
    for (let byte = 0; byte < 256; byte++) {
      if (!validColor(role, byte)) continue;
      for (const x of badges(role, byte, ALIEN)) assert.equal(x.ok, x.ratio >= x.min, `${role} ${byte} ${x.label}`);
    }
  }
});

test("a ratio is cut to one decimal, so a miss never reads as 3.0", () => {
  assert.equal(ratioText(2.96), "2.9:1");
  assert.equal(ratioText(3), "3.0:1");
  assert.equal(ratioText(4.49), "4.4:1");
  assert.equal(ratioText(12.34), "12.3:1");
});
