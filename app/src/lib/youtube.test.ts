// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  installFor,
  NOTICE,
  offer,
  progressAnnouncement,
  progressPercent,
  progressText,
  removeQuestion,
  statusText,
} from "./youtube.ts";

const view = (over = {}) => ({ ytdlp: false, system: false, supported: true, managed: null, checkedAt: null, ...over });
const versions = { ytdlp: "2026.12.06", deno: "2.9.8" };

test("the queue panel offers the button only where AudioMosh can install yt-dlp", () => {
  assert.equal(offer(null), "none");
  assert.equal(offer(view()), "enable");
  assert.equal(offer(view({ supported: false })), "commands");
  assert.equal(offer(view({ ytdlp: true, managed: versions })), "none");
  assert.equal(offer(view({ ytdlp: true, system: true, supported: false })), "none");
});

test("every OS keeps its install commands, and an unknown one gets Linux's", () => {
  assert.deepEqual(installFor("macos").commands, ["brew install yt-dlp deno"]);
  assert.deepEqual(installFor("windows").commands, ["winget install yt-dlp.yt-dlp", "winget install DenoLand.Deno"]);
  assert.deepEqual(installFor("linux").commands, ['pipx install "yt-dlp[default]"']);
  assert.deepEqual(installFor("freebsd"), installFor("linux"));
});

test("progress names the program and the megabytes, and the bar knows its end only with a length", () => {
  assert.equal(progressText(null), "Finding the latest versions…");
  assert.equal(progressText({ step: "ytdlp", bytes: 0, total: null }), "Downloading yt-dlp…");
  assert.equal(progressText({ step: "ytdlp", bytes: 12_300_000, total: 34_500_000 }), "Downloading yt-dlp · 12.3 MB of 34.5 MB");
  assert.equal(progressText({ step: "deno", bytes: 5_000_000, total: null }), "Downloading Deno · 5.0 MB");
  assert.equal(progressText({ step: "install", bytes: 0, total: null }), "Checking and installing…");
  assert.equal(progressPercent({ step: "ytdlp", bytes: 50, total: 200 }), 25);
  assert.equal(progressPercent({ step: "deno", bytes: 300, total: 200 }), 100);
  assert.equal(progressPercent({ step: "deno", bytes: 300, total: null }), null);
  assert.equal(progressPercent({ step: "install", bytes: 0, total: 10 }), null);
  assert.equal(progressPercent(null), null);
});

test("the screen reader hears the step, never the byte count", () => {
  assert.equal(progressAnnouncement(null), "Enabling YouTube links");
  assert.equal(progressAnnouncement({ step: "deno", bytes: 123, total: 456 }), "Downloading Deno");
  assert.equal(progressAnnouncement({ step: "install", bytes: 0, total: null }), "Checking and installing");
});

test("Settings says whose yt-dlp links use", () => {
  assert.equal(statusText(null), "");
  assert.match(statusText(view({ ytdlp: true, managed: versions })), /^On\. AudioMosh installed/);
  assert.equal(statusText(view({ ytdlp: true, system: true })), "Links use the yt-dlp you installed.");
  assert.match(statusText(view({ ytdlp: true, system: true, managed: versions })), /you installed\. AudioMosh's copy/);
  assert.match(statusText(view()), /^Off\. Turn them on with Enable YouTube links/);
  assert.match(statusText(view({ supported: false })), /can't install yt-dlp on this computer/);
});

test("Remove warns that links stop working unless the user has their own yt-dlp", () => {
  assert.match(removeQuestion(view({ ytdlp: true, managed: versions })), /stop working/);
  assert.match(removeQuestion(view({ ytdlp: true, system: true, managed: versions })), /keep using the yt-dlp you installed/);
});

test("the notice is one line", () => {
  assert.ok(!NOTICE.includes("\n"));
  assert.match(NOTICE, /YouTube's terms/);
  assert.match(NOTICE, /responsible for what you play/);
});
