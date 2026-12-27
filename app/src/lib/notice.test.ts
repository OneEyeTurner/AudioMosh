// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { hostChangedText, iso, lovedText, newDeviceText } from "./notice.ts";

test("a friend on a device the host has not seen is named by its Discord name", () => {
  assert.equal(newDeviceText("Bix"), `${iso("Bix")} joined from a new device`);
});

test("a hand-off names who left and who hosts now", () => {
  const text = hostChangedText({ from: "Ada", to: "Bo", toMe: false, how: "left" });
  assert.equal(text, `${iso("Ada")} left. ${iso("Bo")} is hosting now.`);
});

test("a fail-over says the host was lost", () => {
  const text = hostChangedText({ from: "Ada", to: "Bo", toMe: false, how: "lost" });
  assert.equal(text, `Lost ${iso("Ada")}. ${iso("Bo")} is hosting now.`);
});

test("the new host reads that it hosts", () => {
  assert.equal(hostChangedText({ from: "Ada", to: "Bo", toMe: true, how: "lost" }), `Lost ${iso("Ada")}. You are hosting now.`);
});

test("a host that stepped down hears only who hosts now", () => {
  assert.equal(hostChangedText({ from: null, to: "Bo", toMe: false, how: "lost" }), `${iso("Bo")} is hosting now.`);
});

test("the host that handed the room over reads that it is still in", () => {
  const text = hostChangedText({ from: null, to: "Bo", toMe: false, how: "stayed" });
  assert.equal(text, `${iso("Bo")} is the host now. You are still in the room.`);
});

test("the new host of a hand-over reads who handed it the room", () => {
  const text = hostChangedText({ from: "Ada", to: "Bo", toMe: true, how: "stayed" });
  assert.equal(text, `You're the host now. ${iso("Ada")} handed you the room.`);
});

test("another guest of a hand-over reads only who hosts now", () => {
  const text = hostChangedText({ from: "Ada", to: "Bo", toMe: false, how: "stayed" });
  assert.equal(text, `${iso("Bo")} is the host now.`);
});

test("the owner reads who loved which song, each isolated", () => {
  const text = lovedText({ name: "\u05d0\u05d3\u05d4", title: "Night Drive" });
  assert.equal(text, `${iso("\u05d0\u05d3\u05d4")} loved ${iso("Night Drive")}`);
});
