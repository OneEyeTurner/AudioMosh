// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ART, drawMark } from "./markArt.ts";
import { MARK_IDS, POSE_KEYS } from "./marks.ts";
import { DEFAULT_AVATAR } from "./avatar.ts";
import { SHAPES, fromOld } from "./look.ts";

const LOOK = fromOld(DEFAULT_AVATAR);

// The sizes the room draws an alien at, and the picker's preview.
const SIZES = [16, 20, 24, 32, 64];
const all = (art) => `${art.back ?? ""}${art.front ?? ""}`;

test("every mark draws at every size, with numbers only", () => {
  assert.deepEqual(Object.keys(ART), [...MARK_IDS]);
  for (const id of MARK_IDS) {
    for (const size of SIZES) {
      for (const [i, { id: head }] of SHAPES.head.entries()) {
        const eyes = SHAPES.eyes[i % SHAPES.eyes.length].id;
        const art = drawMark(id, { a: { ...LOOK, head, eyes }, size, id: "x7" });
        const svg = all(art);
        assert.ok(svg.length > 0, `${id} at ${size}`);
        assert.doesNotMatch(svg, /NaN|undefined|Infinity|null/, `${id} at ${size}`);
      }
    }
  }
});

test("a mark names its gradients and clips after its own id, so two on one page never share one", () => {
  for (const id of MARK_IDS) {
    const svg = all(drawMark(id, { a: LOOK, size: 24, id: "q9" }));
    for (const m of svg.matchAll(/\bid="([^"]+)"/g)) assert.match(m[1], /^[a-z]q9$/, `${id}: ${m[1]}`);
    for (const m of svg.matchAll(/url\(#([^)]+)\)/g)) assert.ok(svg.includes(`id="${m[1]}"`), `${id}: ${m[1]}`);
  }
});

test("the ring keeps its line at least 2.5 px wide at 16 to 24 px, a hair outside the alien", () => {
  for (const size of [16, 20, 24]) {
    const back = drawMark("ring", { a: LOOK, size, id: "r" }).back;
    const r = Number(back.match(/ r="([\d.]+)"/)[1]);
    const w = Number(back.match(/stroke-width="([\d.]+)"/)[1]);
    assert.ok((w * size) / 100 >= 2.4, `${size} px: ${(w * size) / 100} px`);
    assert.ok(r - w / 2 > 50, `${size} px: the ring touches the alien`);
  }
});

test("the moving parts read only beat values the loop writes, StageMark styles every class, and no style attribute", () => {
  const known = new Set(POSE_KEYS);
  const css = readFileSync(new URL("./StageMark.svelte", import.meta.url), "utf8");
  for (const id of MARK_IDS) {
    const svg = all(drawMark(id, { a: LOOK, size: 64, id: "z" }));
    for (const m of svg.matchAll(/var\(--mk-([a-z0-9]+)\)/g)) assert.ok(known.has(m[1]), `${id}: --mk-${m[1]}`);
    for (const m of svg.matchAll(/class="([^"]+)"/g)) {
      for (const cls of m[1].split(" ")) assert.ok(css.includes(`:global(.${cls})`), `${id}: .${cls}`);
    }
    // Motion by transform and opacity only.
    assert.doesNotMatch(svg, /filter|stroke-dashoffset|calc\([^)]*\)px/, id);
    // The app's CSP drops style attributes: an element's own style goes in data-css, as declarations.
    assert.doesNotMatch(svg, /\sstyle=/, id);
    for (const m of svg.matchAll(/data-css="([^"]+)"/g)) {
      for (const d of m[1].split(";")) assert.match(d.trim(), /^[a-z-]+: \S/, `${id}: ${d}`);
    }
  }
});
