// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";

const SRC = fileURLToPath(new URL("../", import.meta.url));

/** The name an import reaches a path by where case does not count, as on macOS and Windows: `./x.svelte` reaches `x.svelte.ts`. */
const reached = (path) => path.toLowerCase().replace(/\.svelte\.ts$/, ".svelte");

test("no two paths under app/src are one path where case does not count", () => {
  const seen = new Map();
  for (const path of readdirSync(SRC, { recursive: true })) {
    const key = reached(path);
    assert.ok(!seen.has(key), `${seen.get(key)} and ${path} are one path on macOS and Windows: rename one`);
    seen.set(key, path);
  }
});
