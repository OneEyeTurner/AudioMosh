// The maker's parts panel, compiled and rendered on the server as the app renders it: what a screen
// reader and a voice-control user hear for each part's Keep button and for each group of its shapes.
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { compile } from "svelte/compiler";
import { render } from "svelte/server";
import { createRawSnippet } from "svelte";
import { DEFAULT_AVATAR } from "./avatar.ts";
import { ALIEN_SIDE, fromOld } from "./look.ts";
import { SAUCER_SIDE, fromAlien, fromOld as saucerFromOld } from "./saucer.ts";

const source = new URL("./PartsPanel.svelte", import.meta.url);
const { js } = compile(readFileSync(source, "utf8"), { generate: "server", filename: source.pathname });
// Node resolves no import without its extension, and none from a temporary folder by package name.
const code = js.code.replace(/from\s+(['"])([^'"]+)\1/g, (_, q: string, spec: string) =>
  `from ${q}${spec.startsWith(".") ? new URL(spec + ".ts", source).href : import.meta.resolve(spec)}${q}`);
const file = join(mkdtempSync(join(tmpdir(), "parts-panel-")), "PartsPanel.mjs");
writeFileSync(file, code);
const PartsPanel = (await import(file)).default;

const pic = createRawSnippet(() => ({ render: () => "<span></span>" }));
const sides = {
  saucer: { side: SAUCER_SIDE, look: saucerFromOld(fromAlien(DEFAULT_AVATAR)) },
  alien: { side: ALIEN_SIDE, look: fromOld(DEFAULT_AVATAR) },
};

function panel(which: keyof typeof sides, partKey: string, locked: string[] = []): string {
  const { side, look } = sides[which];
  const props = { side, look, partKey, locked, prefix: which, pic, badgesFor: () => [], onpick: () => {}, onlock: () => {} };
  return render(PartsPanel, { props }).body;
}

const attr = (tag: string, name: string) => new RegExp(`\\s${name}="([^"]*)"`).exec(tag)?.[1];
const text = (html: string) =>
  html.replace(/<svg[\s\S]*?<\/svg>/g, "").replace(/<!--[\s\S]*?-->/g, "").replace(/<[^>]+>/g, "").replace(/\s+/g, " ").trim();

/** An element's accessible name as the browser computes it here: its aria-label, else the text of
 * the elements its aria-labelledby names, else its own text. */
function nameOf(html: string, open: RegExp): string {
  const m = open.exec(html);
  assert.ok(m, `no element matches ${open}`);
  const tag = m[0];
  const label = attr(tag, "aria-label");
  if (label !== undefined) return label;
  const by = attr(tag, "aria-labelledby");
  if (by) return by.split(" ").map((id) => text(new RegExp(`<(\\w+)[^>]*\\sid="${id}"[^>]*>([\\s\\S]*?)</\\1>`).exec(html)?.[2] ?? "")).join(" ");
  const name = /^<(\w+)/.exec(tag)![1];
  return text(html.slice(m.index + tag.length, html.indexOf(`</${name}>`, m.index)));
}

const lock = (html: string) => nameOf(html, /<button[^>]*data-testid="\w+-lock"[^>]*>/);
const groups = (html: string) => [...html.matchAll(/<fieldset[^>]*class="tiles[^"]*"[^>]*>/g)].map((m) => nameOf(html.slice(m.index), /<fieldset[^>]*>/));

test("each part's Keep button is named by its visible words, then the part", () => {
  assert.equal(lock(panel("saucer", "hull")), "Keep on Randomize, Hull");
  assert.equal(lock(panel("saucer", "dome")), "Keep on Randomize, Dome");
  assert.equal(lock(panel("alien", "glasses")), "Keep on Randomize, Glasses");
  const kept = panel("saucer", "trail", ["trail"]);
  assert.equal(lock(kept), "Kept on Randomize, Trail");
  assert.equal(attr(/<button[^>]*data-testid="saucer-lock"[^>]*>/.exec(kept)![0], "aria-pressed"), "true", "the pressed state stays aria-pressed");
});

test("each group of shapes is named by its part and its count, and still shows Shape · N", () => {
  assert.deepEqual(groups(panel("saucer", "hull")), ["Hull shape, 10 choices"]);
  assert.deepEqual(groups(panel("saucer", "dome")), ["Dome shape, 6 choices"]);
  assert.deepEqual(groups(panel("saucer", "decal")), ["Decal shape, 8 choices"]);
  assert.deepEqual(groups(panel("alien", "eyes")), ["Eyes, how many, 6 choices", "Eyes, style, 12 choices"]);
  assert.match(text(panel("saucer", "rim")), /Shape · 6/, "the visible legend stays as it was");
});
