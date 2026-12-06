// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ZOOM, contrast, luminance, resolveMotion, resolveTheme, rgb } from "./appearance.ts";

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

// The tokens each theme and accent ends up with, worked out from the `:root` rules in app.css
// the way the browser's cascade would: matching rules by specificity, then by order.
const CSS = readFileSync(new URL("../app.css", import.meta.url), "utf8");
const RULES = [...CSS.matchAll(/(:root(?:\[[^\]]+\])*)\s*\{([^}]*)\}/g)].map((m, order) => {
  const attrs = Object.fromEntries([...m[1].matchAll(/\[data-([a-z]+)="([a-z]+)"\]/g)].map((a) => [a[1], a[2]]));
  const props = Object.fromEntries([...m[2].matchAll(/(--[a-z0-9-]+):\s*([^;]+);/g)].map((p) => [p[1], p[2].trim()]));
  return { attrs, props, order };
});
const THEMES = ["dark", "light"];
const ACCENTS = ["violet", "blue", "teal", "rose"];

function tokens(theme, accent) {
  const on = { theme, accent };
  const hits = RULES.filter((r) => Object.entries(r.attrs).every(([k, v]) => on[k] === v));
  hits.sort((a, b) => Object.keys(a.attrs).length - Object.keys(b.attrs).length || a.order - b.order);
  return Object.assign({}, ...hits.map((r) => r.props));
}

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
  const fails = [];
  const need = (what, fg, bg, min) => {
    const r = contrast(fg, bg);
    if (r < min) fails.push(`${what}: ${r.toFixed(2)} < ${min}`);
  };
  const white = [255, 255, 255];
  for (const theme of THEMES) {
    for (const accent of ACCENTS) {
      const t = tokens(theme, accent);
      const c = (k) => rgb(t[k]);
      const at = `${theme} ${accent}`;
      // Each stop of the soft gradient that marks the stage, a live share and you, over a card.
      const soft = [...t["--live-soft"].matchAll(/rgba\([^)]+\)/g)].map((m) => rgb(m[0], c("--surface")));
      assert.equal(soft.length, 2, at);
      const grounds = { bg: c("--bg"), surface: c("--surface"), "surface-2": c("--surface-2"), "live-soft": soft[0], "live-soft end": soft[1] };
      for (const [name, bg] of Object.entries(grounds)) {
        for (const k of ["--text", "--muted", "--accent-text", "--red-text", "--green-text"]) need(`${at} ${k} on ${name}`, c(k), bg, 4.5);
        need(`${at} --focus on ${name}`, c("--focus"), bg, 3);
      }
      // Buttons and selected choices draw white text on these.
      for (const k of ["--accent-strong", "--accent-deep", "--red-strong"]) need(`${at} white on ${k}`, white, c(k), 4.5);
      for (const k of ["--surface", "--bg"]) need(`${at} --amber-text on --amber-bg over ${k}`, c("--amber-text"), rgb(t["--amber-bg"], c(k)), 4.5);
      need(`${at} --accent border on --surface`, c("--accent"), c("--surface"), 3);
    }
  }
  assert.deepEqual(fails, []);
});
