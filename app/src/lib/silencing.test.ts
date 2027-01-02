// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { SAYS } from "../../stories/fixtures/silencing.ts";
import { stopUntilEnded } from "./silencing.ts";

test("the stories show the sentence Rust says for each verdict", () => {
  const rust = readFileSync(new URL("../../../crates/mosh-audio/src/silencing.rs", import.meta.url), "utf8");
  const says = [...rust.matchAll(/Verdict::(\w+) => \{\s*"([^"]+)"/g)].map(([, name, text]) => [name[0].toLowerCase() + name.slice(1), text]);
  assert.deepEqual(Object.fromEntries(says), SAYS);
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
