// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { contrastFails, rgb } from "./appearance.ts";
import { GROUNDS, albumTokens, fromHsl, palette, paletteOf } from "./theme.ts";
import { THEMES, tokens } from "./css.test-util.ts";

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

test("a read that throws, as a tainted canvas does, lends no palette", () => {
  assert.equal(paletteOf(() => { throw new DOMException("tainted", "SecurityError"); }), null);
  assert.ok(paletteOf(() => fill([0, 200, 0])));
});

test("the tokens keep the cover's hue and fill every one app.css gives an accent", () => {
  const p = palette(fill([0, 200, 60]));
  for (const theme of THEMES) {
    const t = albumTokens(p, theme);
    for (const k of ["--accent", "--accent-strong", "--accent-deep", "--accent-text", "--focus", "--live", "--live-soft", "--glow", "--mood-1", "--mood-2"]) assert.ok(t[k], `${theme} ${k}`);
    assert.ok(near(hueOf(rgb(t["--accent"])), hueOf(p.primary)) <= 6, theme);
  }
});

test("the grounds the album's tokens are checked on are the ones app.css gives each theme", () => {
  for (const theme of THEMES) {
    const t = tokens(theme, "violet");
    assert.deepEqual(GROUNDS[theme], { bg: t["--bg"], surface: t["--surface"], surface2: t["--surface-2"] }, theme);
  }
});

/** Every theme token with the album's accent tokens on top, as the page shows it. */
const shown = (palette, theme) => ({ ...tokens(theme, "violet"), ...albumTokens(palette, theme) });

test("any palette meets the AA rules of app.css's accents, in both themes", () => {
  // Hues every 10 degrees, from gray to pure, black to white, each with a second color from
  // another corner of the wheel, a pale one and a dark one among them.
  const levels = [0.04, 0.1, 0.3, 0.5, 0.7, 0.9, 0.98];
  const sats = [0, 0.05, 0.3, 0.6, 0.9, 1];
  const fails = [];
  let n = 0;
  for (let h = 0; h < 360; h += 10) {
    for (const s of sats) {
      for (const l of levels) {
        const k = n++;
        const secondary = fromHsl((h + 120 + (k % 7) * 20) % 360, sats[k % sats.length], levels[(k * 3) % levels.length]);
        const p = { primary: fromHsl(h, s, l), secondary };
        for (const theme of THEMES) fails.push(...contrastFails(`h${h} s${s} l${l} ${theme}`, shown(p, theme)));
      }
    }
  }
  assert.ok(n > 1500);
  assert.deepEqual(fails, []);
});
