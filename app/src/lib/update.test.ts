// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  actionLabel,
  announcement,
  downloaded,
  failed,
  found,
  initial,
  later,
  megabytes,
  percent,
  progress,
  start,
  upToDate,
} from "./update.ts";

const ready = found(initial, "0.2.0");

test("a found update shows the banner", () => {
  assert.deepEqual(ready.phase, { kind: "ready", version: "0.2.0", error: "" });
});

test("Later hides that version until a newer one appears", () => {
  const s = later(ready);
  assert.deepEqual(s.phase, { kind: "none" });
  assert.equal(found(s, "0.2.0"), s);
  assert.deepEqual(found(s, "0.3.0").phase, { kind: "ready", version: "0.3.0", error: "" });
});

test("a check never interrupts a download or an install", () => {
  const dl = start(ready);
  assert.equal(found(dl, "0.3.0"), dl);
  assert.equal(upToDate(dl), dl);
  const inst = downloaded(dl);
  assert.equal(found(inst, "0.3.0"), inst);
});

test("finding the same version again keeps the last error", () => {
  const s = failed(start(ready), "offline");
  assert.equal(found(s, "0.2.0"), s);
});

test("an up-to-date check hides a withdrawn release", () => {
  assert.deepEqual(upToDate(ready).phase, { kind: "none" });
  assert.equal(upToDate(initial), initial);
});

test("download progress adds up chunks", () => {
  let s = start(ready);
  s = progress(s, { event: "Started", data: { contentLength: 1000 } });
  s = progress(s, { event: "Progress", data: { chunkLength: 250 } });
  s = progress(s, { event: "Progress", data: { chunkLength: 250 } });
  assert.deepEqual(s.phase, { kind: "downloading", version: "0.2.0", received: 500, total: 1000 });
  s = progress(s, { event: "Finished" });
  assert.equal(s.phase.kind === "downloading" && s.phase.received, 1000);
  assert.deepEqual(downloaded(s).phase, { kind: "installing", version: "0.2.0" });
});

test("an unknown size leaves the percentage unknown", () => {
  const s = progress(start(ready), { event: "Started", data: {} });
  assert.equal(s.phase.kind === "downloading" && s.phase.total, null);
  assert.equal(percent(5, null), null);
  assert.equal(percent(5, 0), null);
});

test("progress ignores events outside a download", () => {
  assert.equal(progress(ready, { event: "Progress", data: { chunkLength: 1 } }), ready);
});

test("percent is whole and clamped", () => {
  assert.equal(percent(0, 200), 0);
  assert.equal(percent(199, 200), 99);
  assert.equal(percent(300, 200), 100);
});

test("a failure offers the update again with the reason", () => {
  for (const s of [start(ready), downloaded(start(ready))]) {
    assert.deepEqual(failed(s, "The signature verification failed.").phase, {
      kind: "ready",
      version: "0.2.0",
      error: "The update failed: The signature verification failed.",
    });
  }
  assert.equal(failed(ready, "x"), ready);
  const blank = failed(start(ready), "  ").phase;
  assert.equal(blank.kind === "ready" && blank.error, "The update failed: unknown error.");
});

test("Later and start only act on a waiting update", () => {
  assert.equal(later(initial), initial);
  assert.equal(start(initial), initial);
  const dl = start(ready);
  assert.equal(later(dl), dl);
  assert.equal(start(dl), dl);
});

test("in a room the button says that it leaves the room", () => {
  assert.equal(actionLabel(false), "Restart to update");
  assert.match(actionLabel(true), /leave room/i);
  assert.match(announcement(ready.phase, true), /leave room/i);
});

test("announcements say what changed, not every percent", () => {
  assert.equal(announcement(initial.phase, false), "");
  assert.equal(announcement(ready.phase, false), "AudioMosh 0.2.0 is ready. Restart to update, or choose Later.");
  const dl = progress(start(ready), { event: "Progress", data: { chunkLength: 10 } });
  assert.equal(announcement(dl.phase, false), "Downloading AudioMosh 0.2.0.");
  assert.match(announcement(failed(dl, "offline").phase, false), /failed: offline/);
});

test("sizes read in megabytes", () => {
  assert.equal(megabytes(12_345_678), "12.3 MB");
});
