// The update banner as pure state transitions. `updater.svelte.ts` does the I/O and keeps this
// free of Svelte and Tauri imports, so `node --test` runs the tests in `update.test.ts`.

/** "prod" follows the newest published release. "dev" is AudioMosh Dev, which follows the
 * rolling `dev` prerelease that each push to `main` replaces. */
export type Channel = "prod" | "dev";

/** The first check waits this long after launch, so it never competes with startup. */
export const FIRST_CHECK_MS = 10_000;
/** Then the app checks this often while it stays open. Dev builds land many times a day. */
export const CHECK_EVERY_MS: Record<Channel, number> = { prod: 6 * 60 * 60 * 1000, dev: 30 * 60 * 1000 };
/** How long a check may take before it counts as failed. */
export const CHECK_TIMEOUT_MS = 30_000;
/** How long a download may take. An AppImage is about 100 MB, so this allows about 60 KB/s. */
export const DOWNLOAD_TIMEOUT_MS = 30 * 60 * 1000;

export function productName(c: Channel): string {
  return c === "dev" ? "AudioMosh Dev" : "AudioMosh";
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
  /** The version the user put off with Later. It stays hidden until a newer one appears. */
  dismissed: string | null;
}

/** The plugin's download events, as `@tauri-apps/plugin-updater` reports them. */
export type DownloadEvent =
  | { event: "Started"; data: { contentLength?: number } }
  | { event: "Progress"; data: { chunkLength: number } }
  | { event: "Finished" };

/** Where the user is, as `store.phase` says. */
export type Place = "lobby" | "connecting" | "room";

export const initial: UpdateState = { phase: { kind: "none" }, dismissed: null };

/** Whether a check may run now: never during a download or an install. Nor while a downloaded
 * update waits, because its restart checks again and finds anything newer. */
export function mayCheck(s: UpdateState): boolean {
  const p = s.phase;
  return p.kind === "none" || (p.kind === "ready" && !p.downloaded);
}

/** A check found `version`, newer than the running app. With `background`, the app downloads it
 * before it shows anything. */
export function found(s: UpdateState, version: string, background = false): UpdateState {
  if (!mayCheck(s) || version === s.dismissed) return s;
  if (s.phase.kind === "ready" && s.phase.version === version) return s;
  if (background) {
    return { ...s, phase: { kind: "downloading", version, background, received: 0, total: null } };
  }
  return { ...s, phase: { kind: "ready", version, downloaded: false, error: "" } };
}

/** A check succeeded and found nothing newer, so a release that was withdrawn stops showing. */
export function upToDate(s: UpdateState): UpdateState {
  return s.phase.kind === "ready" && !s.phase.downloaded ? { ...s, phase: { kind: "none" } } : s;
}

/** The user chose Later. */
export function later(s: UpdateState): UpdateState {
  return s.phase.kind === "ready" ? { phase: { kind: "none" }, dismissed: s.phase.version } : s;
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
