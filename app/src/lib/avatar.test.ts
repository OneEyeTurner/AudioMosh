// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DEFAULT_AVATAR, OPTIONS, safe } from "./avatar.ts";

// The enums in `mosh-core`, read from the source: `feature! { /// doc  Name { A, B, ... } }`.
const RUST = readFileSync(new URL("../../../crates/mosh-core/src/avatar.rs", import.meta.url), "utf8");
const camel = (s) => s[0].toLowerCase() + s.slice(1);
const ENUMS = Object.fromEntries(
  [...RUST.matchAll(/feature! \{\s*(?:\/\/\/[^\n]*\n\s*)*([A-Z][A-Za-z]*)\s*\{([^}]*)\}\s*\}/g)].map((m) => [
    m[1],
    m[2].split(",").map((v) => v.trim()).filter(Boolean).map(camel),
  ]),
);
// The struct's fields, in wire order, and the enum each holds.
const FIELDS = [...RUST.match(/pub struct Avatar \{([^}]*)\}/)[1].matchAll(/pub ([a-z]+): ([A-Z][A-Za-z]*),/g)].map((m) => [m[1], m[2]]);

test("the options match mosh-core's enums, field by field and in wire order", () => {
  assert.equal(FIELDS.length, 8);
  assert.deepEqual(Object.keys(OPTIONS), FIELDS.map(([field]) => field));
  for (const [field, enumName] of FIELDS) {
    assert.deepEqual([...OPTIONS[field]], ENUMS[enumName], field);
  }
});

test("the default alien is mosh-core's default", () => {
  const body = RUST.match(/fn default\(\) -> Avatar \{\s*Avatar \{([^}]*)\}/)[1];
  const rust = Object.fromEntries([...body.matchAll(/([a-z]+): [A-Z][A-Za-z]*::([A-Z][A-Za-z]*),/g)].map((m) => [m[1], camel(m[2])]));
  assert.deepEqual(DEFAULT_AVATAR, rust);
});

test("an option the app does not know draws as the default, field by field", () => {
  assert.deepEqual(safe(undefined), DEFAULT_AVATAR);
  assert.deepEqual(safe(null), DEFAULT_AVATAR);
  assert.deepEqual(safe("lime"), DEFAULT_AVATAR);
  assert.deepEqual(safe({}), DEFAULT_AVATAR);
  const mixed = { ...DEFAULT_AVATAR, head: "bean", skin: "https://example.com/a.png", eyes: 3, backdrop: "../../etc" };
  assert.deepEqual(safe(mixed), { ...DEFAULT_AVATAR, head: "bean" });
  const full = { head: "square", eyes: "four", look: "spiral", mouth: "zigzag", top: "fins", extra: "horn", skin: "silver", backdrop: "sand" };
  assert.deepEqual(safe(full), full);
  // Inherited names are not options.
  assert.deepEqual(safe({ ...DEFAULT_AVATAR, head: "toString" }), DEFAULT_AVATAR);
});
