// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { contrast, contrastFails, luminance, rgb } from "./appearance.ts";
import { AMBER_WASH, GRAIN, LAYERS, ROOM_CORNERS, artFrom, artOf, fromHsl, look, palette } from "./theme.ts";
import { CLASSIC, GREY_FIRST, classics, color } from "./look.ts";
import { tagColor } from "./legibility.ts";
import { readFileSync, readdirSync } from "node:fs";
import { ACCENTS, CSS, THEMES, tokens } from "./css.test-util.ts";

/** RGBA bytes of `n` pixels of one color. */
const fill = (c, n = 16) => Array.from({ length: n }, () => [...c, 255]).flat();
const hueOf = ([r, g, b]) => {
  const max = Math.max(r, g, b);
  const d = max - Math.min(r, g, b);
  const h = max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return Math.round(h * 60) % 360;
};
const near = (a, b) => Math.min((a - b + 360) % 360, (b - a + 360) % 360);

test("a cover lends its leading hue, and the next one from another corner of the wheel", () => {
  let p = palette([...fill([255, 0, 0], 10), ...fill([0, 0, 255], 6)]);
  assert.ok(near(hueOf(p.primary), 0) <= 2);
  assert.ok(near(hueOf(p.secondary), 240) <= 2);
  p = palette([...fill([128, 128, 128], 12), ...fill([255, 128, 0], 4)]);
  assert.ok(near(hueOf(p.primary), 30) <= 2, "gray pixels lend nothing");
});

test("red on both ends of the hue wheel stays one red", () => {
  const p = palette([...fill([255, 0, 40], 8), ...fill([255, 40, 0], 8)]);
  assert.ok(near(hueOf(p.primary), 0) <= 8);
  assert.ok(near(hueOf(p.secondary), hueOf(p.primary)) >= 30, "a one-hue cover turns its second color");
});

test("two hues that clash both stay, where the old single hue gave up", () => {
  const p = palette([...fill([255, 0, 0], 8), ...fill([0, 255, 255], 8)]);
  assert.ok(p);
  assert.ok(near(hueOf(p.primary), hueOf(p.secondary)) >= 150);
});

test("gray, dark or empty art lends no palette", () => {
  assert.equal(palette(fill([128, 128, 128])), null);
  assert.equal(palette(fill([20, 10, 10])), null, "too dark to read as a color");
  assert.equal(palette([]), null);
  assert.equal(palette(fill([255, 0, 0], 1).slice(0, 3)), null);
});

test("a cover's swatches are its colors, heaviest first, each where its pixels sit", () => {
  // Left half red, right half blue, on a 4 by 4 sample.
  const px = [];
  for (let i = 0; i < 16; i++) px.push(...(i % 4 < 2 ? [255, 0, 0, 255] : [0, 0, 255, 255]));
  const art = artOf(px);
  assert.equal(art.swatches.length, 2);
  const [red, blue] = art.swatches[0].color[0] === 255 ? art.swatches : [...art.swatches].reverse();
  assert.deepEqual(red.color, [255, 0, 0]);
  assert.deepEqual(blue.color, [0, 0, 255]);
  assert.equal(red.weight + blue.weight, 1);
  assert.ok(red.x < 0.5 && blue.x > 0.5, "the centroids keep the sides");
  // Three red pixels to one blue: the red leads.
  const lopsided = artOf([...fill([255, 0, 0], 12), ...fill([0, 0, 255], 4)]);
  assert.deepEqual(lopsided.swatches[0].color, [255, 0, 0]);
  assert.equal(lopsided.swatches[0].weight, 0.75);
  assert.ok(near(hueOf(art.palette.primary), 0) <= 2 || near(hueOf(art.palette.primary), 240) <= 2);
});

test("a gray cover still lends swatches, with no palette", () => {
  const art = artOf([...fill([40, 40, 40], 8), ...fill([200, 200, 200], 8)]);
  assert.equal(art.swatches.length, 2);
  assert.equal(art.palette, null);
});

test("pixels that are not opaque lend nothing, and an empty cover has no art", () => {
  assert.equal(artOf([]), null);
  assert.equal(artOf(Array.from({ length: 16 }, () => [255, 0, 0, 0]).flat()), null);
  const half = artOf([...fill([255, 0, 0], 8), ...Array.from({ length: 8 }, () => [0, 0, 255, 10]).flat()]);
  assert.equal(half.swatches.length, 1, "the see-through half is left out");
  assert.deepEqual(half.swatches[0].color, [255, 0, 0]);
});

test("a read that throws, as a tainted canvas does, lends no art", () => {
  assert.equal(artFrom(() => { throw new DOMException("tainted", "SecurityError"); }), null);
  assert.ok(artFrom(() => fill([0, 200, 0])));
});

// ---- Generated covers ------------------------------------------------------------------------

/** A small seeded generator (mulberry32), so a failure names a cover that can be rebuilt. */
function seeded(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const SIDE = 32;
/** A 32 by 32 cover from a function of its pixel's place. */
const cover = (color) => Array.from({ length: SIDE * SIDE }, (_, i) => [...color(i % SIDE, Math.floor(i / SIDE)), 255]).flat();
const KINDS = {
  gray: (r) => { const v = Math.round(r() * 255); return cover(() => [v, v, v]); },
  "near black": (r) => { const v = Math.round(r() * 14); return cover((x) => [v, v, v + (x % 2)]); },
  "near white": (r) => { const v = 245 + Math.round(r() * 10); return cover((x, y) => [v, v, v - ((x + y) % 3)]); },
  pale: (r) => { const h = r() * 360; return cover((x) => fromHsl(h + x, 0.25 + r() * 0.2, 0.86 + r() * 0.1)); },
  "vivid one hue": (r) => { const h = r() * 360; const s = 0.7 + r() * 0.3; return cover((x, y) => fromHsl(h + (x - y) / 4, s, 0.25 + 0.5 * ((x + y) / 62))); },
  "two hue clash": (r) => { const h = r() * 360; const l = 0.3 + r() * 0.4; return cover((x) => fromHsl(x < SIDE / 2 ? h : h + 150 + r() * 60, 1, l)); },
  noise: (r) => cover(() => [Math.floor(r() * 256), Math.floor(r() * 256), Math.floor(r() * 256)]),
  "red stamp on paper": (r) => { const paper = [235 + Math.round(r() * 15), 225 + Math.round(r() * 15), 200 + Math.round(r() * 20)]; return cover((x, y) => ((x - 16) ** 2 + (y - 16) ** 2 < 49 ? [200 + Math.round(r() * 40), 20, 30] : paper)); },
};
const PER_KIND = 40;
const covers = Object.entries(KINDS).flatMap(([kind, make], k) => Array.from({ length: PER_KIND }, (_, i) => ({ name: `${kind} #${i}`, art: artOf(make(seeded(k * 1000 + i + 1))) })));

/** A layer's white, as `app.css` writes it: its alpha when white, none when black. */
const white = (v) => {
  const [, c, a] = v.match(/^rgba\((255, 255, 255|0, 0, 0), ([\d.]+)\)$/);
  return c === "0, 0, 0" ? 0 : Number(a);
};
/** The darkest and lightest color the room can show under a stack of `app.css`'s white layers: the
 * ground's colors and the solid sheets, the stack over the lightest, the grain tile's black specks
 * under the darkest and its white ones over the lightest. Built here from `app.css`, apart from
 * `look`, so a stack that `look` leaves out fails. */
function stack(l, shown, theme, layers) {
  const css = tokens(theme, "violet");
  const colors = [l.ground.base, ...l.ground.fields.map((f) => f.color), rgb(shown["--surface"]), rgb(shown["--surface-2"])];
  const a = 1 - [...layers.map((k) => white(css[k])), GRAIN].reduce((p, x) => p * (1 - x), 1);
  const lo = [0, 1, 2].map((i) => Math.round(Math.min(...colors.map((c) => c[i])) * (1 - GRAIN)));
  const hi = [0, 1, 2].map((i) => { const v = Math.max(...colors.map((c) => c[i])); return Math.round(v * (1 - a) + 255 * a); });
  return { lo, hi };
}
/** The stacks the room draws, each as the `app.css` layers over the ground: a row; a field on a row,
 * the most muted text and the status colors sit on; a pressed control on a row, whose fill is no
 * deeper than a row; and the deepest, a hovered control on a row. A row never holds another row,
 * so nothing sits deeper. */
const ROW = ["--row"];
const ON_FIELD = ["--row", "--field"];
const PRESSED = ["--row", "--row"];
const HOVERED = ["--row", "--control-hover"];
/** The ratio of a color against both corners, whichever is worse. */
const worst = (c, corners) => Math.min(contrast(c, corners.hi), contrast(c, corners.lo));

/** The looks a cover gives, in both themes. The tokens are laid over `app.css`'s, as the page shows them. */
function* coverLooks() {
  for (const theme of THEMES) {
    for (const { name, art } of covers) yield { at: `${name} ${theme}`, theme, l: look(art, theme), base: tokens(theme, "violet") };
  }
}
/** The default ground, which Album art off and a stage with no cover show, under each named accent. */
function* defaultLooks() {
  for (const theme of THEMES) {
    for (const accent of ACCENTS.slice(1)) yield { at: `default ${theme} ${accent}`, theme, l: look(null, theme), base: tokens(theme, accent) };
    yield { at: `default ${theme} violet`, theme, l: look(null, theme), base: tokens(theme, "violet") };
  }
}

test("every generated cover holds AA on a row in both themes, and so does every named accent on the default ground", () => {
  const fails = [];
  let n = 0;
  for (const { at, theme, l, base } of [...coverLooks(), ...defaultLooks()]) {
    n++;
    const shown = { ...base, ...l.tokens };
    const row = stack(l, shown, theme, ROW);
    fails.push(...contrastFails(at, shown, row));
    const text = worst(rgb(shown["--text"]), row);
    if (text < 7) fails.push(`${at} --text: ${text.toFixed(2)} < 7`);
    // A cover's own accent draws the bars and borders on the ground; a named one's are app.css's.
    const accent = worst(rgb(shown["--accent"]), row);
    if (l.tokens["--accent"] && accent < 3) fails.push(`${at} --accent: ${accent.toFixed(2)} < 3`);
  }
  assert.ok(n > 400);
  assert.deepEqual(fails.slice(0, 10), []);
});

test("every ground on screen lies between the room's corners, so each name tag holds 3:1 on a row over it", () => {
  const skins = [...Array.from({ length: GREY_FIRST + 8 }, (_, i) => i), ...classics("skin").map((_, i) => CLASSIC + i)].map((b) => color("skin", b).hex);
  const tags = Object.fromEntries(THEMES.map((theme) => [theme, skins.map((s) => rgb(tagColor(s, theme)))]));
  const fails = [];
  const lowest = { dark: Infinity, light: Infinity };
  for (const { at, theme, l, base } of [...coverLooks(), ...defaultLooks()]) {
    const row = stack(l, { ...base, ...l.tokens }, theme, ROW);
    const [lo, hi] = [rgb(ROOM_CORNERS[theme].lo), rgb(ROOM_CORNERS[theme].hi)];
    if (row.lo.some((v, i) => v < lo[i]) || row.hi.some((v, i) => v > hi[i])) fails.push(`${at}: its row's corners pass the room's`);
    for (const [i, tag] of tags[theme].entries()) {
      const r = worst(tag, row);
      lowest[theme] = Math.min(lowest[theme], r);
      if (r < 3) fails.push(`${at} skin ${skins[i]}: ${r.toFixed(2)} < 3`);
    }
  }
  console.log(`name tag on screen, lowest over ${skins.length} skins and every look: ${lowest.dark.toFixed(2)}:1 dark, ${lowest.light.toFixed(2)}:1 light`);
  assert.deepEqual(fails.slice(0, 10), []);
});

test("text holds AA under a hovered control on a row", () => {
  const fails = [];
  for (const { at, theme, l, base } of [...coverLooks(), ...defaultLooks()]) {
    const shown = { ...base, ...l.tokens };
    const r = worst(rgb(shown["--text"]), stack(l, shown, theme, HOVERED));
    if (r < 4.5) fails.push(`${at} --text: ${r.toFixed(2)} < 4.5`);
  }
  assert.deepEqual(fails.slice(0, 10), []);
});

test("muted text and the status colors hold AA on a field on a row", () => {
  const fails = [];
  for (const { at, theme, l, base } of [...coverLooks(), ...defaultLooks()]) {
    const shown = { ...base, ...l.tokens };
    const field = stack(l, shown, theme, ON_FIELD);
    for (const bg of [field.lo, field.hi]) {
      for (const k of ["--muted", "--green-text", "--red-text"]) {
        const r = contrast(rgb(shown[k]), bg);
        if (r < 4.5) fails.push(`${at} ${k}: ${r.toFixed(2)} < 4.5`);
      }
      const amber = contrast(rgb(shown["--amber-text"]), rgb(shown["--amber-bg"], bg));
      if (amber < 4.5) fails.push(`${at} --amber-text on its wash: ${amber.toFixed(2)} < 4.5`);
    }
  }
  assert.deepEqual(fails.slice(0, 10), []);
});

/** A color's HSL lightness and saturation. */
const lightness = ([r, g, b]) => (Math.max(r, g, b) + Math.min(r, g, b)) / 510;
const saturation = ([r, g, b]) => {
  const [mx, mn] = [Math.max(r, g, b) / 255, Math.min(r, g, b) / 255];
  const l = (mx + mn) / 2;
  return mx === mn ? 0 : (mx - mn) / (1 - Math.abs(2 * l - 1));
};

test("red, amber and green stay those colors, and muted text stays apart from the text, on every ground", () => {
  const fails = [];
  const hues = { "--red-text": 0, "--amber-text": 40, "--green-text": 142 };
  for (const { at, l, base } of [...coverLooks(), ...defaultLooks()]) {
    const shown = { ...base, ...l.tokens };
    for (const [k, hue] of Object.entries(hues)) {
      const c = rgb(shown[k]);
      // Lighter than 0.8 reads as pink or cream, darker than 0.2 as brown or black.
      if (lightness(c) < 0.2 || lightness(c) > 0.8) fails.push(`${at} ${k} ${shown[k]}: lightness ${lightness(c).toFixed(2)}`);
      if (saturation(c) < 0.5 || near(hueOf(c), hue) > 12) fails.push(`${at} ${k} ${shown[k]}: not its hue`);
    }
    const apart = contrast(rgb(shown["--text"]), rgb(shown["--muted"]));
    if (apart < 1.6) fails.push(`${at} --muted ${shown["--muted"]} against --text ${shown["--text"]}: ${apart.toFixed(2)} < 1.6`);
  }
  assert.deepEqual(fails.slice(0, 10), []);
});

test("a pressed control's accent icon keeps 3:1 on a row", () => {
  const fails = [];
  for (const { at, theme, l, base } of [...coverLooks(), ...defaultLooks()]) {
    const shown = { ...base, ...l.tokens };
    const r = worst(rgb(shown["--accent-text"]), stack(l, shown, theme, PRESSED));
    if (r < 3) fails.push(`${at} --accent-text: ${r.toFixed(2)} < 3`);
  }
  assert.deepEqual(fails.slice(0, 10), []);
});

test("a cover's buttons keep white text", () => {
  const fails = [];
  for (const { at, l } of coverLooks()) {
    for (const k of ["--accent-strong", "--accent-deep"]) {
      const r = contrast([255, 255, 255], rgb(l.tokens[k]));
      if (r < 4.5) fails.push(`${at} white on ${k}: ${r.toFixed(2)} < 4.5`);
    }
  }
  assert.deepEqual(fails.slice(0, 10), []);
});

test("every generated cover really does have colors to lend, so the property test is not empty", () => {
  assert.ok(covers.every((c) => c.art), "every kind gives art");
  assert.ok(covers.filter((c) => c.art.palette).length > covers.length / 4, "a good share have a vivid hue");
  assert.ok(covers.filter((c) => !c.art.palette).length > 20, "and some are gray, dark or pale");
});

test("every ground color sits inside the theme's band", () => {
  const bands = { dark: [0.006, 0.06], light: [0.62, 0.86] };
  const out = [];
  for (const { at, theme, l } of coverLooks()) {
    for (const f of [{ color: l.ground.base }, ...l.ground.fields]) {
      const y = luminance(f.color);
      if (y < bands[theme][0] - 0.005 || y > bands[theme][1] + 0.005) out.push(`${at}: ${y.toFixed(4)}`);
    }
  }
  assert.deepEqual(out.slice(0, 10), []);
});

test("a cover's fields keep their anchors, grow with their share and are never louder than opaque", () => {
  const { ground } = look(covers[0].art, "dark");
  assert.deepEqual(ground.fields.map((f) => [f.x, f.y]), [[0.18, 0.2], [0.84, 0.24], [0.22, 0.86], [0.8, 0.82]]);
  for (const f of ground.fields) assert.ok(f.alpha > 0 && f.alpha <= 1 && f.size >= 0.5 && f.size <= 1.5);
  // A one-color cover repeats its heaviest swatch on every anchor.
  const flat = look(artOf(fill([200, 40, 40], 64)), "dark").ground;
  assert.equal(new Set(flat.fields.map((f) => f.color.join())).size, 1);
  assert.deepEqual(flat.fields[0].color, flat.base);
  assert.equal(flat.fields[0].size, 1.5);
});

test("no cover and a cover that fails to read give the default ground, with no accent of its own", () => {
  for (const theme of THEMES) {
    const none = look(null, theme);
    assert.deepEqual(look(artFrom(() => { throw new Error("tainted"); }), theme), none, `${theme} unreadable`);
    assert.equal(none.tokens["--accent"], undefined, "the accent stays with app.css");
    assert.equal(none.ground.fields.length, 4);
    // The default ground is the app's own: dark navy in the dark theme, pale in the light one.
    assert.equal(luminance(none.ground.base) < 0.05, theme === "dark", theme);
  }
});

test("a cover gives its own ground and the accent tokens app.css has for a named accent", () => {
  const art = covers.find((c) => c.name === "vivid one hue #0").art;
  for (const theme of THEMES) {
    const album = look(art, theme);
    assert.notDeepEqual(album.ground, look(null, theme).ground);
    for (const k of ["--accent", "--accent-strong", "--accent-deep", "--accent-text", "--focus", "--live", "--mood-1", "--mood-2"]) assert.ok(album.tokens[k], `${theme} ${k}`);
    assert.ok(near(hueOf(rgb(album.tokens["--accent"])), hueOf(art.palette.primary)) <= 8, theme);
  }
  // A gray cover has no vivid hue, so its accent is violet's.
  const gray = look(covers.find((c) => c.name === "gray #0").art, "dark");
  assert.ok(near(hueOf(rgb(gray.tokens["--accent"])), 262) <= 6);
});

test("the root takes the ground's colors for the stage's visuals to read", () => {
  const { tokens: t, ground } = look(covers[3].art, "dark");
  for (const k of ["--ground-base", "--ground-1", "--ground-2", "--ground-3", "--ground-4", "--bg", "--surface", "--surface-2", "--border", "--mood-1", "--mood-2"]) assert.match(t[k], /^#[0-9a-f]{6}$/, k);
  assert.equal(t["--bg"], t["--ground-base"]);
  assert.equal(t["--ground-1"], "#" + ground.fields[0].color.map((v) => v.toString(16).padStart(2, "0")).join(""));
});

test("the layers app.css draws over the ground are the ones the contrast proof allows for", () => {
  const alpha = (v) => Number(v.match(/rgba\(255, 255, 255, ([\d.]+)\)/)[1]);
  for (const theme of THEMES) {
    const t = tokens(theme, "violet");
    assert.equal(alpha(t["--row"]), LAYERS[theme].row, `${theme} --row`);
    assert.equal(white(t["--field"]), LAYERS[theme].field, `${theme} --field`);
    assert.equal(alpha(t["--control-hover"]), LAYERS[theme].controlHover, `${theme} --control-hover`);
    // Every other layer is no deeper than the one the proof counts in its place.
    assert.ok(alpha(t["--control"]) <= LAYERS[theme].controlHover, `${theme} --control`);
    for (const stop of t["--live-soft"].match(/rgba\([^)]+\)/g)) assert.ok(alpha(stop) <= LAYERS[theme].row, `${theme} --live-soft`);
  }
  assert.equal(GRAIN, 0.025);
});

test("muted text and the status colors never sit on a control's fill, which the proof does not count", () => {
  const dir = new URL("./", import.meta.url);
  const styles = [CSS, ...readdirSync(dir).filter((f) => f.endsWith(".svelte")).map((f) => readFileSync(new URL(f, dir), "utf8"))];
  const rules = styles.flatMap((css) => [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(([, sel, body]) => ({ sel: sel.trim(), body })));
  const rule = (s) => rules.find((r) => r.sel === s)?.body ?? "";
  const colorOf = (body) => body.match(/(?:^|[;\s])color:\s*([^;]+)/)?.[1].trim();
  const quiet = /var\(--(muted|red-text|green-text|amber-text)\)/;
  // A fill sets its text's color, itself or in the rule for its element at rest: an inherited color
  // could be a muted title's or a warning's.
  for (const { sel, body } of rules.filter((r) => /background:\s*var\(--control(-hover)?\)/.test(r.body))) {
    for (const one of sel.split(",").map((s) => s.trim())) {
      const color = colorOf(body) ?? colorOf(rule(one.replace(/:[a-z-]+(\([^)]*\))?/g, "")));
      assert.ok(color && !quiet.test(color), `${one} fills with a control, and its text is ${color ?? "its parent's color"}`);
    }
  }
  // `.btn` fills every button with `--control`, and with `--control-hover` under the pointer, so a
  // danger button takes its fill away, and turns solid when hovered.
  assert.match(rule(".btn-danger"), /background:\s*transparent/);
  assert.match(rule(".btn-danger:hover:not(:disabled), .btn-danger.solid"), /background:\s*var\(--red-strong\);[^}]*color:\s*#fff/);
});

test("the amber wash the contrast proof settles over is app.css's --amber-bg", () => {
  for (const theme of THEMES) {
    const [, r, g, b, a] = tokens(theme, "violet")["--amber-bg"].match(/rgba\((\d+), (\d+), (\d+), ([\d.]+)\)/).map(Number);
    assert.deepEqual({ color: [r, g, b], alpha: a }, AMBER_WASH[theme], theme);
  }
});

test("the first-paint grounds in app.css read too, and so does every named accent on them", () => {
  for (const theme of THEMES) {
    for (const accent of ACCENTS) assert.deepEqual(contrastFails(`${theme} ${accent}`, tokens(theme, accent)), []);
  }
});

test("only App.svelte's appearance effect writes the root's style", () => {
  // A custom property set on the root reaches every element, so the page restyles in full on each
  // write: the marks' beat values went there every frame, and the page drew a third of its frames.
  const src = new URL("../", import.meta.url);
  const files = readdirSync(src, { recursive: true }).filter((f) => /\.(ts|svelte)$/.test(f) && !f.endsWith(".test.ts"));
  const writers = files.filter((f) => /(?:documentElement|\broot)\.style\b/.test(readFileSync(new URL(f, src), "utf8")));
  assert.deepEqual(writers, ["App.svelte"]);
});
