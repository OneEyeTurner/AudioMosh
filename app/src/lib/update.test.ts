// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  actionLabel,
  announcement,
  CHECK_EVERY_MS,
  downloaded,
  failed,
  found,
  initial,
  later,
  mayCheck,
  megabytes,
  nextStep,
  percent,
  productName,
  progress,
  start,
  upToDate,
  visible,
  wait,
} from "./update.ts";

const ready = found(initial, "0.2.0");
// What a dev build holds after it downloaded 0.2.1-dev.7 in the background.
const fetched = downloaded(found(initial, "0.2.1-dev.7", true));

test("a found update shows the banner", () => {
  assert.deepEqual(ready.phase, { kind: "ready", version: "0.2.0", downloaded: false, error: "" });
  assert.ok(visible(ready.phase));
});

test("Later hides that version until a newer one appears", () => {
  const s = later(ready);
  assert.deepEqual(s.phase, { kind: "none" });
  assert.equal(found(s, "0.2.0"), s);
  assert.deepEqual(found(s, "0.3.0").phase, { kind: "ready", version: "0.3.0", downloaded: false, error: "" });
});

test("a check never interrupts a download or an install", () => {
  const dl = start(ready);
  assert.equal(mayCheck(dl), false);
  assert.equal(found(dl, "0.3.0"), dl);
  assert.equal(upToDate(dl), dl);
  const inst = downloaded(dl);
  assert.equal(mayCheck(inst), false);
  assert.equal(found(inst, "0.3.0"), inst);
});

test("finding the same version again keeps the last error", () => {
  const s = failed(start(ready), "offline");
  assert.ok(mayCheck(s));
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
  assert.deepEqual(s.phase, { kind: "downloading", version: "0.2.0", background: false, received: 500, total: 1000 });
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
      downloaded: false,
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

test("a background download shows nothing until it is verified", () => {
  const s = found(initial, "0.2.1-dev.7", true);
  assert.equal(s.phase.kind, "downloading");
  assert.equal(visible(s.phase), false);
  assert.equal(announcement(s.phase, false, "AudioMosh Dev"), "");
  assert.deepEqual(fetched.phase, { kind: "ready", version: "0.2.1-dev.7", downloaded: true, error: "" });
  assert.equal(announcement(fetched.phase, false, "AudioMosh Dev"), "AudioMosh Dev 0.2.1-dev.7 is ready. Restart to update, or choose Later.");
});

test("a failed background download stays quiet, and the next check retries", () => {
  const s = failed(found(initial, "0.2.1-dev.7", true), "offline");
  assert.deepEqual(s.phase, { kind: "none" });
  assert.equal(s.dismissed, null);
  assert.equal(found(s, "0.2.1-dev.7", true).phase.kind, "downloading");
});

test("a downloaded update installs without downloading again", () => {
  assert.deepEqual(start(fetched).phase, { kind: "installing", version: "0.2.1-dev.7" });
});

test("a downloaded update stops the checks, so the held download stays in use", () => {
  assert.equal(mayCheck(fetched), false);
  assert.equal(found(fetched, "0.2.1-dev.8", true), fetched);
  assert.equal(upToDate(fetched), fetched);
  assert.deepEqual(later(fetched), { phase: { kind: "none" }, dismissed: "0.2.1-dev.7" });
});

test("the update leaves a room only if the button said so at the click", () => {
  assert.equal(nextStep("lobby", "lobby"), "install");
  assert.equal(nextStep("room", "lobby"), "install");
  assert.equal(nextStep("room", "room"), "leave");
  assert.equal(nextStep("connecting", "room"), "leave");
  // Entered a room during the download: the button never promised to leave it.
  assert.equal(nextStep("lobby", "room"), "wait");
  // Still connecting: there is no room to leave cleanly yet.
  assert.equal(nextStep("room", "connecting"), "wait");
  assert.equal(nextStep("lobby", "connecting"), "wait");
});

test("waiting keeps the download and asks again", () => {
  const inst = downloaded(start(ready));
  const s = wait(inst);
  assert.deepEqual(s.phase, { kind: "ready", version: "0.2.0", downloaded: true, error: "" });
  assert.deepEqual(start(s).phase, { kind: "installing", version: "0.2.0" });
  assert.equal(wait(ready), ready);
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

test("dev checks every 30 minutes under its own name", () => {
  assert.equal(CHECK_EVERY_MS.dev, 30 * 60 * 1000);
  assert.equal(CHECK_EVERY_MS.prod, 6 * 60 * 60 * 1000);
  assert.equal(productName("dev"), "AudioMosh Dev");
  assert.equal(productName("prod"), "AudioMosh");
});

test("sizes read in megabytes", () => {
  assert.equal(megabytes(12_345_678), "12.3 MB");
});
