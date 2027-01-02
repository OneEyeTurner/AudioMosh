// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { CAME_BACK, SAYS, STAYED_SILENT, TAP_SAYS, UNKNOWN } from "../../stories/fixtures/silencing.ts";
import { stopUntilEnded } from "./silencing.ts";

const source = (path: string) => readFileSync(new URL(`../../../${path}`, import.meta.url), "utf8");

test("the stories show the sentence Rust says for each verdict", () => {
  for (const [path, says] of [["silencing.rs", SAYS], ["silencing/tap.rs", TAP_SAYS]] as const) {
    const rust = [...source(`crates/mosh-audio/src/${path}`).matchAll(/Verdict::(\w+) => \{\s*"([^"]+)"/g)].map(([, name, text]) => [name[0].toLowerCase() + name.slice(1), text]);
    assert.deepEqual(Object.fromEntries(rust), says);
  }
});

test("the stories show what Rust says to each answer about a crash", () => {
  const rust = source("app/src-tauri/src/silencing/tap.rs");
  for (const says of [CAME_BACK, STAYED_SILENT, UNKNOWN]) assert.ok(rust.includes(`"${says}"`), says);
});

test("a Stop clicked before the backend began the test still stops it", async () => {
  let asked = 0;
  let running = true;
  await stopUntilEnded(() => running, async () => {
    asked += 1;
    // The first one finds nothing: the test begins after it.
    if (asked === 2) running = false;
  });
  assert.equal(asked, 2);
});
