// The update banner and the Updates section of Settings as pure state transitions.
// `updater.svelte.ts` does the I/O and keeps this free of Svelte and Tauri imports, so
// `node --test` runs the tests in `update.test.ts`. Time is an argument.

/** "prod" follows the newest published release. "dev" is AudioMosh Dev, which follows the
 * rolling `dev` prerelease that each push to `main` replaces. */
export type Channel = "prod" | "dev";

/** The first check waits this long after launch, so it never competes with startup. */
export const FIRST_CHECK_MS = 10_000;
/** Then the app checks this often while it stays open. Dev builds land many times a day. */
export const CHECK_EVERY_MS: Record<Channel, number> = { prod: 6 * 60 * 60 * 1000, dev: 5 * 60 * 1000 };
/** How long a check may take before it counts as failed. */
export const CHECK_TIMEOUT_MS = 30_000;
/** How long a download may take. An AppImage is about 100 MB, so this allows about 60 KB/s. */
export const DOWNLOAD_TIMEOUT_MS = 30 * 60 * 1000;

export function productName(c: Channel): string {
  return c === "dev" ? "AudioMosh Dev" : "AudioMosh";
}

/** What AudioMosh Dev tells its testers once it stops updating: dev builds are a setting in
 * AudioMosh now. `seen` is the notice's flag in localStorage. AudioMosh 0.3.0 and older have no
 * such setting yet, so the notice says it arrives with the next update. */
export const MOVED = {
  title: "AudioMosh Dev is now a setting in AudioMosh.",
  steps: "Install AudioMosh, then turn on Get dev builds in Settings, Updates. If you don't see it yet, it comes with AudioMosh's next update.",
  stays: "This app no longer updates. Its settings and identity stay here and don't carry over to AudioMosh.",
  seenKey: "mosh.devMovedSeen",
} as const;

/** Whether the move notice shows: only in AudioMosh Dev, until the tester closes it once. */
export function showMoveNotice(moved: boolean, seen: string | null): boolean {
  return moved && seen !== "1";
}

export type UpdatePhase =
  /** Nothing to show: no update found, or the user chose Later. */
  | { kind: "none" }
  /** An update waits for the user. `downloaded` means it is downloaded and verified, so the button
   * only installs it. `error` says why the last attempt failed, if one did. */
  | { kind: "ready"; version: string; downloaded: boolean; error: string }
  /** A `background` download shows nothing. Dev builds download before they ask. */
  | { kind: "downloading"; version: string; background: boolean; received: number; total: number | null }
  /** Downloaded and verified: leaving the room, installing and restarting. */
  | { kind: "installing"; version: string };

export interface UpdateState {
  phase: UpdatePhase;
  /** The version the user put off with Later. It stays hidden until a newer one appears, or
   * until the user checks for updates. */
  dismissed: string | null;
  /** Whether this install may update itself, as `update_info` says. */
  allowed: Allowed;
  /** The check that runs now, if one does. Only one runs at a time. A manual one is the Settings
   * button's. */
  checking: "timed" | "manual" | null;
  /** How the last check ended, for Settings. Null before the first one ends. */
  last: LastCheck | null;
}

/** Unknown until `update_info` answers. `why` is its `blocker`. */
export type Allowed = { kind: "unknown" } | { kind: "yes" } | { kind: "no"; why: string };

/** `at` is when the check ended, in ms since the epoch. `reason` is already in plain words. */
export type LastCheck = { at: number } & (
  | { kind: "upToDate" }
  | { kind: "found"; version: string }
  | { kind: "failed"; reason: string }
);

/** The plugin's download events, as `@tauri-apps/plugin-updater` reports them. */
export type DownloadEvent =
  | { event: "Started"; data: { contentLength?: number } }
  | { event: "Progress"; data: { chunkLength: number } }
  | { event: "Finished" };

/** Where the user is, as `store.phase` says. */
export type Place = "lobby" | "connecting" | "room";

export const initial: UpdateState = {
  phase: { kind: "none" },
  dismissed: null,
  allowed: { kind: "unknown" },
  checking: null,
  last: null,
};

/** `update_info` answered. A blocker means this install never checks. */
export function allow(s: UpdateState, blocker: string | null): UpdateState {
  return { ...s, allowed: blocker ? { kind: "no", why: blocker } : { kind: "yes" } };
}

/** Whether a check may run now: never during a download or an install. Nor while a downloaded
 * update waits, because its restart checks again and finds anything newer. */
export function mayCheck(s: UpdateState): boolean {
  const p = s.phase;
  return p.kind === "none" || (p.kind === "ready" && !p.downloaded);
}

/** Whether a check may start now: updates are allowed, no check runs, and `mayCheck` holds. The
 * Check for updates button is enabled exactly when this is true. */
export function canCheck(s: UpdateState): boolean {
  return s.allowed.kind === "yes" && !s.checking && mayCheck(s);
}

/** A check starts. Returns `s` itself when it may not, so a manual check never doubles up with a
 * timed one. A manual check is the user trying again, so it clears the last failed attempt's
 * error. */
export function begin(s: UpdateState, manual: boolean): UpdateState {
  if (!canCheck(s)) return s;
  const p = s.phase;
  const phase = manual && p.kind === "ready" && p.error ? { ...p, error: "" } : p;
  return { ...s, phase, checking: manual ? "manual" : "timed" };
}

/** The check, and any background download it started, is over. */
export function done(s: UpdateState): UpdateState {
  return s.checking ? { ...s, checking: null } : s;
}

/** A check found `version`, newer than the running app. With `background`, the app downloads it
 * before it shows anything. A download or an install under way keeps its update, so then the
 * result is dropped. A manual check brings back a version put off with Later, because the user
 * asked. */
export function found(s: UpdateState, version: string, background: boolean, now: number): UpdateState {
  if (!mayCheck(s)) return s;
  const dismissed = s.checking === "manual" ? null : s.dismissed;
  const t = { ...s, dismissed, last: { kind: "found", version, at: now } as const };
  if (version === dismissed) return t;
  if (s.phase.kind === "ready" && s.phase.version === version) return t;
  if (background) {
    return { ...t, phase: { kind: "downloading", version, background, received: 0, total: null } };
  }
  return { ...t, phase: { kind: "ready", version, downloaded: false, error: "" } };
}

/** A check succeeded and found nothing newer, so a release that was withdrawn stops showing. */
export function upToDate(s: UpdateState, now: number): UpdateState {
  if (!mayCheck(s)) return s;
  const t = { ...s, last: { kind: "upToDate", at: now } as const };
  return s.phase.kind === "ready" && !s.phase.downloaded ? { ...t, phase: { kind: "none" } } : t;
}

/** The check, or the background download it started, failed. `reason` is in plain words: see
 * `plainError`. The banner stays as it was, and only Settings shows this. */
export function checkFailed(s: UpdateState, reason: string, now: number): UpdateState {
  return { ...s, last: { kind: "failed", reason, at: now } };
}

/** Network failures as the updater plugin words them: reqwest's "error sending request", DNS,
 * refused connections and timeouts. */
const UNREACHABLE = /error sending request|connect|dns|resolve|timed? ?out|network|offline/i;
const TIMED_OUT = /timed? ?out/i;

/** A check's or a download's error, as the plugin gives it, in plain words. */
export function plainError(raw: string, step: "check" | "download"): string {
  // The plugin wraps some download errors in backticks.
  const why = raw.trim().replace(/^`(.*)`$/s, "$1").replace(/\.$/, "") || "unknown error";
  // A download that started and then ran out of time did reach GitHub.
  if (step === "download" && TIMED_OUT.test(why)) return "The download took too long. Try again.";
  if (UNREACHABLE.test(why)) return "Couldn't reach GitHub. Check your connection and try again.";
  // GitHub answered, but not with a manifest: a 404 while a release is being replaced, say.
  if (step === "check" && /valid release JSON/i.test(why)) {
    return "GitHub has no update information right now. Try again in a few minutes.";
  }
  return step === "check" ? `The check failed: ${why}.` : `The download failed: ${why}.`;
}

/** The user chose Later. */
export function later(s: UpdateState): UpdateState {
  return s.phase.kind === "ready" ? { ...s, phase: { kind: "none" }, dismissed: s.phase.version } : s;
}

/** The user chose to update: download it with progress, or install it if it is downloaded. */
export function start(s: UpdateState): UpdateState {
  const p = s.phase;
  if (p.kind !== "ready") return s;
  if (p.downloaded) return { ...s, phase: { kind: "installing", version: p.version } };
  return { ...s, phase: { kind: "downloading", version: p.version, background: false, received: 0, total: null } };
}

export function progress(s: UpdateState, e: DownloadEvent): UpdateState {
  const p = s.phase;
  if (p.kind !== "downloading") return s;
  switch (e.event) {
    case "Started":
      return { ...s, phase: { ...p, received: 0, total: e.data.contentLength || null } };
    case "Progress":
      return { ...s, phase: { ...p, received: p.received + e.data.chunkLength } };
    case "Finished":
      return { ...s, phase: { ...p, received: p.total ?? p.received } };
  }
}

/** The download finished and its signature checked out. A background download now asks the
 * user. One the user started goes on to install. */
export function downloaded(s: UpdateState): UpdateState {
  const p = s.phase;
  if (p.kind !== "downloading") return s;
  if (p.background) return { ...s, phase: { kind: "ready", version: p.version, downloaded: true, error: "" } };
  return { ...s, phase: { kind: "installing", version: p.version } };
}

/** What to do once the update is downloaded. The user agreed to leave a room only if they were
 * in one, or entering one, when they clicked, because only then did the button say so. Anyone
 * who entered a room since, or is still connecting, gets the banner back and decides again. */
export function nextStep(atClick: Place, now: Place): "install" | "leave" | "wait" {
  if (now === "lobby") return "install";
  if (now === "room" && atClick !== "lobby") return "leave";
  return "wait";
}

/** The install did not start, and the update stays downloaded for the next click. */
export function wait(s: UpdateState): UpdateState {
  const p = s.phase;
  return p.kind === "installing" ? { ...s, phase: { kind: "ready", version: p.version, downloaded: true, error: "" } } : s;
}

/** The download, the install or the restart failed. A download the user started offers the
 * update again with the reason. A background download fails quietly, and the next check retries. */
export function failed(s: UpdateState, reason: string): UpdateState {
  const p = s.phase;
  if (p.kind === "downloading" && p.background) return { ...s, phase: { kind: "none" } };
  if (p.kind !== "downloading" && p.kind !== "installing") return s;
  const why = reason.trim().replace(/\.$/, "") || "unknown error";
  return { ...s, phase: { kind: "ready", version: p.version, downloaded: false, error: `The update failed: ${why}.` } };
}

/** Whether the banner shows. */
export function visible(p: UpdatePhase): boolean {
  return p.kind === "ready" || p.kind === "installing" || (p.kind === "downloading" && !p.background);
}

/** Whole percent downloaded, or null while the size is unknown. */
export function percent(received: number, total: number | null): number | null {
  if (!total || total <= 0) return null;
  return Math.min(100, Math.max(0, Math.floor((received / total) * 100)));
}

export function megabytes(bytes: number): string {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

/** The update button. In a room, or on the way into one, it says that it leaves the room,
 * because the app restarts. */
export function actionLabel(inRoom: boolean): string {
  return inRoom ? "Leave room and restart" : "Restart to update";
}

/** What the screen reader hears when the banner changes. Progress stays on the progress bar. */
export function announcement(p: UpdatePhase, inRoom: boolean, name = "AudioMosh"): string {
  if (!visible(p)) return "";
  switch (p.kind) {
    case "ready":
      return p.error || `${name} ${p.version} is ready. ${actionLabel(inRoom)}, or choose Later.`;
    case "downloading":
      return `Downloading ${name} ${p.version}.`;
    case "installing":
      return `Installing ${name} ${p.version}. It restarts in a moment.`;
    default:
      return "";
  }
}

/** The Updates section's status line, and how it reads: an error, good news, an update to act
 * on, or neutral. The first that applies wins: a blocker, an install or a download under way, a
 * running check, a waiting update, then how the last check ended. */
export function checkStatus(
  s: UpdateState,
  running: string,
  name = "AudioMosh",
): { text: string; tone: "muted" | "ok" | "accent" | "error" } {
  const p = s.phase;
  const last = s.last;
  if (s.allowed.kind === "unknown") return { text: "", tone: "muted" };
  if (s.allowed.kind === "no") return { text: `This copy can't update itself: ${s.allowed.why}.`, tone: "muted" };
  if (p.kind === "installing") return { text: `Installing version ${p.version}. ${name} restarts in a moment.`, tone: "accent" };
  if (p.kind === "downloading") return { text: `Downloading version ${p.version}…`, tone: "accent" };
  if (s.checking) return { text: "Checking…", tone: "muted" };
  if (p.kind === "ready") {
    if (p.error) return { text: p.error, tone: "error" };
    // A check that failed after this version was found. It is still ready.
    if (last?.kind === "failed") return { text: `${last.reason} Version ${p.version} is still ready.`, tone: "error" };
    return { text: `Version ${p.version} is ready.`, tone: "accent" };
  }
  if (!last) return { text: "", tone: "muted" };
  switch (last.kind) {
    case "failed":
      return { text: last.reason, tone: "error" };
    case "found":
      // Only a version put off with Later gets here: any other found version is in `phase`.
      return { text: `You chose Later for version ${last.version}. Check again to get it.`, tone: "muted" };
    case "upToDate":
      return { text: running ? `You're up to date (${running}).` : "You're up to date.", tone: "ok" };
  }
}

/** How long ago `at` was, for "Last checked …". */
export function ago(at: number, now: number): string {
  const min = Math.floor((now - at) / 60_000);
  if (min < 1) return "just now";
  if (min < 60) return min === 1 ? "1 minute ago" : `${min} minutes ago`;
  const h = Math.floor(min / 60);
  if (h < 24) return h === 1 ? "1 hour ago" : `${h} hours ago`;
  const d = Math.floor(h / 24);
  return d === 1 ? "1 day ago" : `${d} days ago`;
}

/** How often the channel checks on its own, for the Updates section. */
export function everyText(c: Channel): string {
  const min = CHECK_EVERY_MS[c] / 60_000;
  return min % 60 === 0 ? `every ${min / 60} hours` : `every ${min} minutes`;
}

/** What installing does, in order. */
export interface InstallSteps {
  /** Leaves or takes back the marker that tells the relaunched app to ignore a link in its
   * arguments. */
  mark(on: boolean): Promise<void>;
  install(): Promise<void>;
  relaunch(): Promise<void>;
}

/** Installs and restarts. The restart repeats this process's arguments, which may hold the link
 * that opened it, and on Windows `install` itself exits the app and the installer restarts it, so
 * the marker goes down before `install`. It comes back up if either step fails. */
export async function installAndRelaunch(steps: InstallSteps): Promise<void> {
  await steps.mark(true).catch(() => {});
  try {
    await steps.install();
    await steps.relaunch();
  } catch (e) {
    await steps.mark(false).catch(() => {});
    throw e;
  }
}
