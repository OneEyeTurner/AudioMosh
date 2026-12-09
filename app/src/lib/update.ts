// The update banner and the Updates group of Settings, About, as pure state transitions.
// `updater.svelte.ts` does the I/O and keeps this free of Svelte and Tauri imports, so
// `node --test` runs the tests in `update.test.ts`. Time is an argument.

/** The `updateChannel` setting. "stable" follows published releases. "dev" follows the rolling
 * `dev` prerelease that each push to `main` replaces: "Get dev builds (from main)". */
export type Channel = "stable" | "dev";

/** The first check waits this long after launch, so it never competes with startup. */
export const FIRST_CHECK_MS = 10_000;
/** Then the app checks this often while it stays open. Dev builds land many times a day. */
export const CHECK_EVERY_MS: Record<Channel, number> = { stable: 6 * 60 * 60 * 1000, dev: 5 * 60 * 1000 };
/** How long a check may take before it counts as failed. */
export const CHECK_TIMEOUT_MS = 30_000;
/** How long a download may take. An AppImage is about 100 MB, so this allows about 60 KB/s. */
export const DOWNLOAD_TIMEOUT_MS = 30 * 60 * 1000;

/** The checkbox in Settings, About, Updates, and what it says under it. */
export const DEV_LABEL = "Get dev builds (from main)";
export const DEV_HELP = "Dev builds may not join rooms of friends on stable.";
export const DEV_OFF_HELP = "Turn this off to go back to the latest stable release.";

/** The setting the checkbox saves. */
export function channelFor(checked: boolean): { updateChannel: Channel } {
  return { updateChannel: checked ? "dev" : "stable" };
}

/** Whether `version` is a dev build of main: `X.Y.Z-dev.N`. A release candidate is not. */
export function devBuild(version: string): boolean {
  return /^\d+\.\d+\.\d+-dev\./.test(version);
}

/** Whether the checkbox waits: during a download or an install the user started, which the
 * switch would not stop. A background download stops, so it does not hold the box. */
export function channelLocked(s: UpdateState): boolean {
  const p = s.phase;
  return p.kind === "installing" || (p.kind === "downloading" && !p.background);
}

/** The user turned dev builds on or off, and the setting saved. An update of the other channel
 * goes, with Later, the last check's result and a check or background download still running,
 * except one the user is already downloading or installing. The updater checks again at once
 * and ignores what the old check finds. */
export function switchChannel(s: UpdateState): UpdateState {
  if (channelLocked(s)) return { ...s, dismissed: null, last: null };
  return { ...s, phase: { kind: "none" }, checking: null, dismissed: null, last: null };
}

export type UpdatePhase =
  /** Nothing to show: no update found, or the user chose Later. */
  | { kind: "none" }
  /** An update waits for the user. `downloaded` means it is downloaded and verified, so the button
   * only installs it. `error` says why the last attempt failed, if one did. */
  | { kind: "ready"; version: string; downloaded: boolean; error: string; toStable: boolean }
  /** A `background` download shows nothing. Dev builds download before they ask. */
  | { kind: "downloading"; version: string; background: boolean; received: number; total: number | null; toStable: boolean }
  /** Downloaded and verified: leaving the room, installing and restarting. */
  | { kind: "installing"; version: string; toStable: boolean };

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

/** A check found `version`, which the running app may install: newer, or with `toStable` the
 * stable release a dev build goes back to. With `background`, the app downloads it before it
 * shows anything. A download or an install under way keeps its update, so then the result is
 * dropped. A manual check brings back a version put off with Later, because the user asked. */
export function found(s: UpdateState, version: string, background: boolean, now: number, toStable = false): UpdateState {
  if (!mayCheck(s)) return s;
  const dismissed = s.checking === "manual" ? null : s.dismissed;
  const t = { ...s, dismissed, last: { kind: "found", version, at: now } as const };
  if (version === dismissed) return t;
  if (s.phase.kind === "ready" && s.phase.version === version) return t;
  if (background) {
    return { ...t, phase: { kind: "downloading", version, background, received: 0, total: null, toStable } };
  }
  return { ...t, phase: { kind: "ready", version, downloaded: false, error: "", toStable } };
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
  if (p.downloaded) return { ...s, phase: { kind: "installing", version: p.version, toStable: p.toStable } };
  return {
    ...s,
    phase: { kind: "downloading", version: p.version, background: false, received: 0, total: null, toStable: p.toStable },
  };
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
  if (p.background) return { ...s, phase: { kind: "ready", version: p.version, downloaded: true, error: "", toStable: p.toStable } };
  return { ...s, phase: { kind: "installing", version: p.version, toStable: p.toStable } };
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
  return p.kind === "installing"
    ? { ...s, phase: { kind: "ready", version: p.version, downloaded: true, error: "", toStable: p.toStable } }
    : s;
}

/** The download, the install or the restart failed. A download the user started offers the
 * update again with the reason. A background download fails quietly, and the next check retries. */
export function failed(s: UpdateState, reason: string): UpdateState {
  const p = s.phase;
  if (p.kind === "downloading" && p.background) return { ...s, phase: { kind: "none" } };
  if (p.kind !== "downloading" && p.kind !== "installing") return s;
  const why = reason.trim().replace(/\.$/, "") || "unknown error";
  return {
    ...s,
    phase: { kind: "ready", version: p.version, downloaded: false, error: `The update failed: ${why}.`, toStable: p.toStable },
  };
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
 * because the app restarts. Going back to stable installs an older version, so it does not say
 * "update". */
export function actionLabel(inRoom: boolean, toStable = false): string {
  if (inRoom) return "Leave room and restart";
  return toStable ? "Restart to install" : "Restart to update";
}

/** What the banner says. A dev build going back to stable says so, even when that release
 * sorts above the dev build. */
export function bannerTitle(p: UpdatePhase): string {
  switch (p.kind) {
    case "ready":
      return p.toStable ? `Go back to stable ${p.version}` : `AudioMosh ${p.version} is ready`;
    case "downloading":
      return p.toStable ? `Downloading stable ${p.version}…` : `Downloading AudioMosh ${p.version}…`;
    case "installing":
      return `Installing ${p.toStable ? "stable" : "AudioMosh"} ${p.version}. It restarts in a moment.`;
    default:
      return "";
  }
}

/** What the screen reader hears when the banner changes. Progress stays on the progress bar. */
export function announcement(p: UpdatePhase, inRoom: boolean): string {
  if (!visible(p)) return "";
  switch (p.kind) {
    case "ready":
      return p.error || `${bannerTitle(p)}. ${actionLabel(inRoom, p.toStable)}, or choose Later.`;
    case "downloading":
      return bannerTitle(p).replace(/…$/, ".");
    default:
      return bannerTitle(p);
  }
}

/** The Updates group's status line, and how it reads: an error, good news, an update to act
 * on, or neutral. The first that applies wins: a blocker, an install or a download under way, a
 * running check, a waiting update, then how the last check ended. `channel` is the saved
 * setting: a dev build on the stable channel with nothing to go back to says so. */
export function checkStatus(
  s: UpdateState,
  running: string,
  channel: Channel = "stable",
): { text: string; tone: "muted" | "ok" | "accent" | "error" } {
  const p = s.phase;
  const last = s.last;
  if (s.allowed.kind === "unknown") return { text: "", tone: "muted" };
  if (s.allowed.kind === "no") return { text: `This copy can't update itself: ${s.allowed.why}.`, tone: "muted" };
  const what = (v: string, toStable: boolean) => (toStable ? `stable ${v}` : `version ${v}`);
  if (p.kind === "installing") return { text: `Installing ${what(p.version, p.toStable)}. AudioMosh restarts in a moment.`, tone: "accent" };
  if (p.kind === "downloading") return { text: `Downloading ${what(p.version, p.toStable)}…`, tone: "accent" };
  if (s.checking) return { text: "Checking…", tone: "muted" };
  if (p.kind === "ready") {
    if (p.error) return { text: p.error, tone: "error" };
    // A check that failed after this version was found. It is still ready.
    if (last?.kind === "failed") return { text: `${last.reason} ${p.toStable ? "Stable" : "Version"} ${p.version} is still ready.`, tone: "error" };
    if (p.toStable) return { text: `Go back to stable ${p.version}: restart to install it.`, tone: "accent" };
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
      // Between a version bump on main and its release, the stable channel has nothing at or
      // above the release this dev build grew from.
      if (channel === "stable" && devBuild(running)) {
        return { text: `No stable release to go back to yet. This dev build (${running}) stays until one is out.`, tone: "muted" };
      }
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

/** How often the channel checks on its own, for the Updates group. */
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
