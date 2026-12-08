// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { ACCENTS, RULES, THEMES, tokens } from "./css.test-util.ts";
import { ZOOM, contrast, contrastFails, luminance, resolveMotion, resolveTheme, rgb } from "./appearance.ts";

test("System follows the system, and a choice overrides it", () => {
  assert.equal(resolveTheme("system", true), "light");
  assert.equal(resolveTheme("system", false), "dark");
  assert.equal(resolveTheme("light", false), "light");
  assert.equal(resolveTheme("dark", true), "dark");
  assert.equal(resolveMotion("system", true), "reduce");
  assert.equal(resolveMotion("system", false), "full");
  assert.equal(resolveMotion("reduce", false), "reduce");
  assert.equal(resolveMotion("full", true), "full");
});

test("normal text is the default size and large is larger", () => {
  assert.equal(ZOOM.normal, 1);
  assert.ok(ZOOM.large > 1 && ZOOM.large <= 1.25);
});

test("the contrast arithmetic matches known values", () => {
  assert.equal(contrast([0, 0, 0], [255, 255, 255]), 21);
  assert.equal(contrast([255, 255, 255], [255, 255, 255]), 1);
  assert.equal(Math.round(contrast(rgb("#767676"), rgb("#ffffff")) * 100) / 100, 4.54);
  assert.equal(luminance(rgb("#000000")), 0);
  assert.deepEqual(rgb("rgba(255, 255, 255, 0.5)", [0, 0, 0]), [128, 128, 128]);
  assert.deepEqual(rgb("rgb(1, 2, 3)"), [1, 2, 3]);
  assert.throws(() => rgb("rgba(1, 2, 3, 0.5)"));
  assert.throws(() => rgb("red"));
});

test("app.css has a rule for every accent in both themes", () => {
  for (const theme of THEMES) {
    for (const accent of ACCENTS.slice(1)) {
      const rule = RULES.find((r) => r.attrs.accent === accent && (theme === "dark" ? !r.attrs.theme : r.attrs.theme === theme));
      assert.ok(rule, `${theme} ${accent}`);
      for (const k of ["--accent", "--accent-strong", "--accent-deep", "--accent-text", "--focus", "--live", "--live-soft"]) assert.ok(rule.props[k], `${theme} ${accent} ${k}`);
    }
  }
  // Each combination differs from violet in its own theme.
  for (const theme of THEMES) {
    const violet = tokens(theme, "violet");
    for (const accent of ACCENTS.slice(1)) assert.notEqual(tokens(theme, accent)["--accent-strong"], violet["--accent-strong"], `${theme} ${accent}`);
  }
});

test("every theme and accent meets WCAG AA contrast", () => {
  const fails = THEMES.flatMap((theme) => ACCENTS.flatMap((accent) => contrastFails(`${theme} ${accent}`, tokens(theme, accent))));
  assert.deepEqual(fails, []);
});
