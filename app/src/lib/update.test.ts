// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  installAndRelaunch,
  actionLabel,
  ago,
  allow,
  announcement,
  bannerTitle,
  begin,
  canCheck,
  channelFor,
  channelLocked,
  CHECK_EVERY_MS,
  checkFailed,
  checkStatus,
  DEV_HELP,
  DEV_LABEL,
  DEV_OFF_HELP,
  devBuild,
  done,
  downloaded,
  everyText,
  failed,
  found,
  initial,
  later,
  mayCheck,
  megabytes,
  nextStep,
  percent,
  plainError,
  progress,
  start,
  switchChannel,
  upToDate,
  visible,
  wait,
} from "./update.ts";

/** When the checks in these tests end. */
const T = 1_700_000_000_000;
const ready = found(initial, "0.2.0", false, T);
// What a dev build holds after it downloaded 0.2.1-dev.7 in the background.
const fetched = downloaded(found(initial, "0.2.1-dev.7", true, T));

test("a found update shows the banner", () => {
  assert.deepEqual(ready.phase, { kind: "ready", version: "0.2.0", downloaded: false, error: "", toStable: false });
  assert.ok(visible(ready.phase));
});

test("Later hides that version until a newer one appears", () => {
  const s = later(ready);
  assert.deepEqual(s.phase, { kind: "none" });
  assert.deepEqual(found(s, "0.2.0", false, T).phase, { kind: "none" });
  assert.deepEqual(found(s, "0.3.0", false, T).phase, { kind: "ready", version: "0.3.0", downloaded: false, error: "", toStable: false });
});

test("a check never interrupts a download or an install", () => {
  const dl = start(ready);
  assert.equal(mayCheck(dl), false);
  assert.equal(found(dl, "0.3.0", false, T), dl);
  assert.equal(upToDate(dl, T), dl);
  const inst = downloaded(dl);
  assert.equal(mayCheck(inst), false);
  assert.equal(found(inst, "0.3.0", false, T), inst);
});

test("finding the same version again keeps the last error", () => {
  const s = failed(start(ready), "offline");
  assert.ok(mayCheck(s));
  assert.equal(found(s, "0.2.0", false, T).phase, s.phase);
});

test("an up-to-date check hides a withdrawn release", () => {
  assert.deepEqual(upToDate(ready, T).phase, { kind: "none" });
  assert.deepEqual(upToDate(initial, T), { ...initial, last: { kind: "upToDate", at: T } });
});

test("download progress adds up chunks", () => {
  let s = start(ready);
  s = progress(s, { event: "Started", data: { contentLength: 1000 } });
  s = progress(s, { event: "Progress", data: { chunkLength: 250 } });
  s = progress(s, { event: "Progress", data: { chunkLength: 250 } });
  assert.deepEqual(s.phase, { kind: "downloading", version: "0.2.0", background: false, received: 500, total: 1000, toStable: false });
  s = progress(s, { event: "Finished" });
  assert.equal(s.phase.kind === "downloading" && s.phase.received, 1000);
  assert.deepEqual(downloaded(s).phase, { kind: "installing", version: "0.2.0", toStable: false });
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
      toStable: false,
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
  const s = found(initial, "0.2.1-dev.7", true, T);
  assert.equal(s.phase.kind, "downloading");
  assert.equal(visible(s.phase), false);
  assert.equal(announcement(s.phase, false), "");
  assert.deepEqual(fetched.phase, { kind: "ready", version: "0.2.1-dev.7", downloaded: true, error: "", toStable: false });
  assert.equal(announcement(fetched.phase, false), "AudioMosh 0.2.1-dev.7 is ready. Restart to update, or choose Later.");
});

test("a failed background download stays quiet, and the next check retries", () => {
  const s = failed(found(initial, "0.2.1-dev.7", true, T), "offline");
  assert.deepEqual(s.phase, { kind: "none" });
  assert.equal(s.dismissed, null);
  assert.equal(found(s, "0.2.1-dev.7", true, T).phase.kind, "downloading");
});

test("a downloaded update installs without downloading again", () => {
  assert.deepEqual(start(fetched).phase, { kind: "installing", version: "0.2.1-dev.7", toStable: false });
});

test("a downloaded update stops the checks, so the held download stays in use", () => {
  assert.equal(mayCheck(fetched), false);
  assert.equal(found(fetched, "0.2.1-dev.8", true, T), fetched);
  assert.equal(upToDate(fetched, T), fetched);
  assert.deepEqual(later(fetched), { ...fetched, phase: { kind: "none" }, dismissed: "0.2.1-dev.7" });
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
  assert.deepEqual(s.phase, { kind: "ready", version: "0.2.0", downloaded: true, error: "", toStable: false });
  assert.deepEqual(start(s).phase, { kind: "installing", version: "0.2.0", toStable: false });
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

test("dev builds are checked every 5 minutes, stable every 6 hours", () => {
  assert.equal(CHECK_EVERY_MS.dev, 5 * 60 * 1000);
  assert.equal(CHECK_EVERY_MS.stable, 6 * 60 * 60 * 1000);
});

test("sizes read in megabytes", () => {
  assert.equal(megabytes(12_345_678), "12.3 MB");
});

// Settings: the Check for updates button.

const on = allow(initial, null);
const OFFLINE = "error sending request for url (https://github.com/OneEyeTurner/AudioMosh/releases/download/dev/update.json)";

test("no check runs before update_info answers, or when the install cannot update", () => {
  assert.equal(canCheck(initial), false);
  assert.equal(begin(initial, true), initial);
  assert.equal(checkStatus(initial, "0.2.0").text, "");
  const off = allow(initial, "debug builds do not update themselves");
  assert.deepEqual(off.allowed, { kind: "no", why: "debug builds do not update themselves" });
  assert.equal(canCheck(off), false);
  assert.equal(begin(off, true), off);
  assert.equal(checkStatus(off, "0.2.0").text, "This copy can't update itself: debug builds do not update themselves.");
  assert.ok(canCheck(on));
});

test("a manual check never doubles up with a running one", () => {
  const timed = begin(on, false);
  assert.equal(timed.checking, "timed");
  assert.equal(begin(on, true).checking, "manual");
  assert.equal(canCheck(timed), false);
  assert.equal(begin(timed, true), timed);
  assert.equal(begin(timed, false), timed);
  assert.deepEqual(checkStatus(timed, "0.2.0"), { text: "Checking…", tone: "muted" });
  const after = done(upToDate(timed, T));
  assert.equal(after.checking, null);
  assert.ok(canCheck(after));
  assert.equal(done(after), after);
});

test("no check starts during a download, an install or while a downloaded update waits", () => {
  for (const s of [start(found(on, "0.3.0", false, T)), downloaded(start(found(on, "0.3.0", false, T))), downloaded(found(on, "0.3.0-dev.2", true, T))]) {
    assert.equal(canCheck(s), false);
    assert.equal(begin(s, true), s);
  }
});

test("a manual check that finds nothing says so, with the running version and the time", () => {
  const s = done(upToDate(begin(on, true), T));
  assert.deepEqual(s.last, { kind: "upToDate", at: T });
  assert.deepEqual(checkStatus(s, "0.2.1-dev.9", "dev"), { text: "You're up to date (0.2.1-dev.9).", tone: "ok" });
  assert.equal(checkStatus(s, "").text, "You're up to date.");
});

test("a manual check that finds a release offers it", () => {
  const s = done(found(begin(on, true), "0.3.0", false, T));
  assert.deepEqual(s.phase, { kind: "ready", version: "0.3.0", downloaded: false, error: "", toStable: false });
  assert.deepEqual(checkStatus(s, "0.2.0"), { text: "Version 0.3.0 is ready.", tone: "accent" });
  assert.ok(canCheck(s));
});

test("a manual check on dev shows the download, then offers the restart", () => {
  let s = found(begin(on, true), "0.2.1-dev.9", true, T);
  s = progress(s, { event: "Started", data: { contentLength: 100 } });
  assert.deepEqual(checkStatus(s, "0.2.1-dev.8"), { text: "Downloading version 0.2.1-dev.9…", tone: "accent" });
  s = done(downloaded(s));
  assert.deepEqual(checkStatus(s, "0.2.1-dev.8"), { text: "Version 0.2.1-dev.9 is ready.", tone: "accent" });
  assert.equal(canCheck(s), false);
  assert.match(checkStatus(start(s), "0.2.1-dev.8").text, /^Installing version 0.2.1-dev.9. AudioMosh restarts/);
});

test("a failed manual check says why in plain words", () => {
  const s = done(checkFailed(begin(on, true), plainError(OFFLINE, "check"), T));
  assert.deepEqual(s.phase, { kind: "none" });
  assert.deepEqual(checkStatus(s, "0.2.0"), { text: "Couldn't reach GitHub. Check your connection and try again.", tone: "error" });
  assert.ok(canCheck(s));
});

test("a failed background download is quiet in the banner and shown in Settings", () => {
  let s = found(begin(on, true), "0.2.1-dev.9", true, T);
  s = failed(s, OFFLINE);
  s = done(checkFailed(s, plainError(OFFLINE, "download"), T));
  assert.equal(visible(s.phase), false);
  assert.equal(checkStatus(s, "0.2.1-dev.8").text, "Couldn't reach GitHub. Check your connection and try again.");
});

test("a manual check brings back a version put off with Later; a timed one does not", () => {
  const put = later(done(found(begin(on, false), "0.3.0", false, T)));
  assert.equal(put.dismissed, "0.3.0");
  assert.equal(checkStatus(put, "0.2.0").text, "You chose Later for version 0.3.0. Check again to get it.");
  const timed = found(begin(put, false), "0.3.0", false, T + 1);
  assert.deepEqual(timed.phase, { kind: "none" });
  assert.equal(timed.dismissed, "0.3.0");
  const manual = found(begin(put, true), "0.3.0", false, T + 1);
  assert.equal(manual.dismissed, null);
  assert.deepEqual(manual.phase, { kind: "ready", version: "0.3.0", downloaded: false, error: "", toStable: false });
});

test("a manual check that fails keeps the version put off with Later", () => {
  const put = later(found(on, "0.3.0", false, T));
  const s = done(checkFailed(begin(put, true), "Couldn't reach GitHub. Check your connection and try again.", T + 1));
  assert.equal(s.dismissed, "0.3.0");
  assert.deepEqual(found(begin(s, false), "0.3.0", false, T + 2).phase, { kind: "none" });
});

test("a check result never replaces a download or an install, and is not recorded", () => {
  // The user clicked Restart while a manual check ran.
  const dl = start(begin(found(on, "0.3.0", false, T), true));
  assert.equal(dl.checking, "manual");
  assert.equal(dl.phase.kind, "downloading");
  assert.equal(found(dl, "0.4.0", false, T + 1), dl);
  assert.equal(upToDate(dl, T + 1), dl);
});

test("a failed check while an update waits says so, and the update stays ready", () => {
  const s = done(checkFailed(begin(found(on, "0.3.0", false, T), false), "Couldn't reach GitHub. Check your connection and try again.", T + 1));
  assert.deepEqual(s.phase, { kind: "ready", version: "0.3.0", downloaded: false, error: "", toStable: false });
  assert.deepEqual(checkStatus(s, "0.2.0"), {
    text: "Couldn't reach GitHub. Check your connection and try again. Version 0.3.0 is still ready.",
    tone: "error",
  });
  // A check that then finds it again clears the failure.
  assert.equal(checkStatus(done(found(begin(s, true), "0.3.0", false, T + 2)), "0.2.0").text, "Version 0.3.0 is ready.");
});

test("a manual check clears the last failed install's error; a timed one keeps it", () => {
  const s = failed(start(found(on, "0.3.0", false, T)), "disk full");
  const timed = found(begin(s, false), "0.3.0", false, T + 1);
  assert.deepEqual(timed.phase, { kind: "ready", version: "0.3.0", downloaded: false, error: "The update failed: disk full.", toStable: false });
  const manual = found(begin(s, true), "0.3.0", false, T + 1);
  assert.deepEqual(manual.phase, { kind: "ready", version: "0.3.0", downloaded: false, error: "", toStable: false });
});

test("a failed install shows its reason as the status", () => {
  const s = failed(start(found(on, "0.3.0", false, T)), "disk full");
  assert.deepEqual(checkStatus(s, "0.2.0"), { text: "The update failed: disk full.", tone: "error" });
});

test("plugin errors read in plain words", () => {
  assert.equal(plainError(OFFLINE, "check"), "Couldn't reach GitHub. Check your connection and try again.");
  assert.equal(plainError("operation timed out", "check"), "Couldn't reach GitHub. Check your connection and try again.");
  assert.equal(plainError("operation timed out", "download"), "The download took too long. Try again.");
  assert.equal(plainError("error sending request for url (https://example.invalid/a.AppImage)", "download"), "Couldn't reach GitHub. Check your connection and try again.");
  assert.equal(plainError("`Download request failed with status: 404 Not Found`", "download"), "The download failed: Download request failed with status: 404 Not Found.");
  assert.equal(plainError("Could not fetch a valid release JSON from the remote", "check"), "GitHub has no update information right now. Try again in a few minutes.");
  assert.equal(plainError("invalid updater binary format", "download"), "The download failed: invalid updater binary format.");
  assert.equal(plainError("expected value at line 1 column 1.", "check"), "The check failed: expected value at line 1 column 1.");
  assert.equal(plainError(" ", "check"), "The check failed: unknown error.");
});

test("last checked reads in plain time", () => {
  assert.equal(ago(T, T), "just now");
  assert.equal(ago(T, T - 5_000), "just now");
  assert.equal(ago(T, T + 59_999), "just now");
  assert.equal(ago(T, T + 60_000), "1 minute ago");
  assert.equal(ago(T, T + 45 * 60_000), "45 minutes ago");
  assert.equal(ago(T, T + 60 * 60_000), "1 hour ago");
  assert.equal(ago(T, T + 7 * 60 * 60_000), "7 hours ago");
  assert.equal(ago(T, T + 24 * 60 * 60_000), "1 day ago");
  assert.equal(ago(T, T + 3 * 24 * 60 * 60_000), "3 days ago");
});

test("each channel says how often it checks", () => {
  assert.equal(everyText("dev"), "every 5 minutes");
  assert.equal(everyText("stable"), "every 6 hours");
});

test("the relaunch marker goes down before the install, which exits the app on Windows", async () => {
  const run = async (fail) => {
    const log = [];
    const steps = {
      mark: async (on) => void log.push(on ? "mark" : "unmark"),
      install: async () => {
        log.push("install");
        if (fail === "install") throw new Error("no");
      },
      relaunch: async () => {
        log.push("relaunch");
        if (fail === "relaunch") throw new Error("no");
      },
    };
    const err = await installAndRelaunch(steps).then(() => null, (e) => e.message);
    return { log, err };
  };
  assert.deepEqual(await run(null), { log: ["mark", "install", "relaunch"], err: null });
  assert.deepEqual(await run("install"), { log: ["mark", "install", "unmark"], err: "no" });
  assert.deepEqual(await run("relaunch"), { log: ["mark", "install", "relaunch", "unmark"], err: "no" });
});

test("a marker that cannot be written does not stop the update", async () => {
  const log = [];
  await installAndRelaunch({
    mark: async () => {
      throw new Error("read-only");
    },
    install: async () => void log.push("install"),
    relaunch: async () => void log.push("relaunch"),
  });
  assert.deepEqual(log, ["install", "relaunch"]);
});

// The channel setting: "Get dev builds (from main)".

test("the checkbox says what it does and what it risks", () => {
  assert.equal(DEV_LABEL, "Get dev builds (from main)");
  assert.equal(DEV_HELP, "Dev builds may not join rooms of friends on stable.");
  assert.match(DEV_OFF_HELP, /go back to the latest stable release/);
  assert.deepEqual(channelFor(true), { updateChannel: "dev" });
  assert.deepEqual(channelFor(false), { updateChannel: "stable" });
});

test("a dev build is told apart by its version", () => {
  assert.equal(devBuild("0.3.1-dev.42"), true);
  assert.equal(devBuild("0.3.0"), false);
  assert.equal(devBuild("0.4.0-rc.1"), false);
  assert.equal(devBuild(""), false);
});

test("unticking on a dev build offers to go back to stable, in its own words", () => {
  const s = done(found(begin(on, true), "0.3.0", false, T, true));
  assert.deepEqual(s.phase, { kind: "ready", version: "0.3.0", downloaded: false, error: "", toStable: true });
  assert.equal(bannerTitle(s.phase), "Go back to stable 0.3.0");
  assert.equal(actionLabel(false, true), "Restart to install");
  assert.match(actionLabel(true, true), /leave room/i);
  assert.equal(announcement(s.phase, false), "Go back to stable 0.3.0. Restart to install, or choose Later.");
  assert.deepEqual(checkStatus(s, "0.3.1-dev.42"), { text: "Go back to stable 0.3.0: restart to install it.", tone: "accent" });
  const dl = start(s);
  assert.equal(bannerTitle(dl.phase), "Downloading stable 0.3.0…");
  assert.equal(checkStatus(dl, "0.3.1-dev.42").text, "Downloading stable 0.3.0…");
  const inst = downloaded(dl);
  assert.equal(bannerTitle(inst.phase), "Installing stable 0.3.0. It restarts in a moment.");
  assert.deepEqual(wait(inst).phase, { kind: "ready", version: "0.3.0", downloaded: true, error: "", toStable: true });
  assert.deepEqual(failed(dl, "offline").phase, {
    kind: "ready",
    version: "0.3.0",
    downloaded: false,
    error: "The update failed: offline.",
    toStable: true,
  });
});

test("a dev build on stable with no stable release to go back to says so", () => {
  const s = done(upToDate(begin(on, true), T));
  assert.deepEqual(checkStatus(s, "0.3.1-dev.42", "stable"), {
    text: "No stable release to go back to yet. This dev build (0.3.1-dev.42) stays until one is out.",
    tone: "muted",
  });
  assert.equal(checkStatus(s, "0.3.1-dev.42", "dev").text, "You're up to date (0.3.1-dev.42).");
  assert.equal(checkStatus(s, "0.3.0", "stable").text, "You're up to date (0.3.0).");
});

test("switching channels drops the other channel's update, Later and running check", () => {
  const held = { ...done(found(begin(on, false), "0.3.1-dev.9", false, T)), dismissed: "0.3.1-dev.8" };
  assert.deepEqual(switchChannel(held), { ...held, phase: { kind: "none" }, dismissed: null, last: null, checking: null });
  const bg = found(begin(on, false), "0.3.1-dev.9", true, T);
  assert.equal(bg.checking, "timed");
  assert.equal(channelLocked(bg), false);
  const off = switchChannel(bg);
  assert.deepEqual(off.phase, { kind: "none" });
  assert.equal(canCheck(off), true);
});

test("switching channels keeps an update the user is downloading or installing", () => {
  const dl = start(done(found(begin(on, true), "0.3.0", false, T, true)));
  assert.equal(channelLocked(dl), true);
  assert.equal(switchChannel(dl).phase, dl.phase);
  const inst = downloaded(dl);
  assert.equal(channelLocked(inst), true);
  assert.equal(switchChannel(inst).phase, inst.phase);
});
