// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { hostChangedText, iso, lovedText } from "./notice.ts";

test("a hand-off names who left and who hosts now", () => {
  const text = hostChangedText({ from: "Ada", to: "Bo", toMe: false, lost: false });
  assert.equal(text, `${iso("Ada")} left. ${iso("Bo")} is hosting now.`);
});

test("a fail-over says the host was lost", () => {
  const text = hostChangedText({ from: "Ada", to: "Bo", toMe: false, lost: true });
  assert.equal(text, `Lost ${iso("Ada")}. ${iso("Bo")} is hosting now.`);
});

test("the new host reads that it hosts", () => {
  assert.equal(hostChangedText({ from: "Ada", to: "Bo", toMe: true, lost: true }), `Lost ${iso("Ada")}. You are hosting now.`);
});

test("a host that stepped down hears only who hosts now", () => {
  assert.equal(hostChangedText({ from: null, to: "Bo", toMe: false, lost: true }), `${iso("Bo")} is hosting now.`);
});

test("the owner reads who loved which song, each isolated", () => {
  const text = lovedText({ name: "\u05d0\u05d3\u05d4", title: "Night Drive" });
  assert.equal(text, `${iso("\u05d0\u05d3\u05d4")} loved ${iso("Night Drive")}`);
});
