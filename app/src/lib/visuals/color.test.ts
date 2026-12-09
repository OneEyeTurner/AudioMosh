// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { parseColor, restGray } from "./color.ts";

test("the forms a webview writes a computed color in all read as the same color", () => {
  const violet = [139, 92, 246];
  for (const t of ["#8b5cf6", "#8B5CF6", "rgb(139, 92, 246)", "rgb(139 92 246)", "rgba(139, 92, 246, 1)", "rgb(139 92 246 / 0.5)", "  rgb(139,92,246)  ", "color(srgb 0.545098 0.360784 0.964706)"]) {
    const c = parseColor(t);
    assert.ok(c, t);
    c.forEach((v, i) => assert.ok(Math.abs(v - violet[i]) < 0.01, `${t}: ${c}`));
  }
  assert.deepEqual(parseColor("#fff"), [255, 255, 255]);
  assert.deepEqual(parseColor("rgb(100%, 0%, 50%)"), [255, 0, 127.5]);
});

test("a color in the middle of a transition keeps its fractions", () => {
  assert.deepEqual(parseColor("rgb(139.5, 92.25, 246)"), [139.5, 92.25, 246]);
});

test("a color it does not read is no color, and a channel is held to 0 to 255", () => {
  for (const t of ["", "violet", "hsl(262 90% 66%)", "rgb(1, 2)", "var(--accent)", "#12", "#ggg", "rgb(a, b, c)"]) assert.equal(parseColor(t), null, t);
  assert.deepEqual(parseColor("rgb(300, -4, 10)"), [255, 0, 10]);
});

test("the rest gray lifts the border in the dark theme and darkens it in the light one", () => {
  const dark = restGray([36, 42, 54], true);
  const light = restGray([216, 220, 230], false);
  dark.forEach((v, i) => assert.ok(v > [36, 42, 54][i] && v < [58, 66, 83][i] + 12, `dark ${v}`));
  light.forEach((v, i) => assert.ok(v < [216, 220, 230][i] && v > [195, 201, 214][i] - 12, `light ${v}`));
});
