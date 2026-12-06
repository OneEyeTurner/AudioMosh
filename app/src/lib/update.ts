// The update banner as pure state transitions. `updater.svelte.ts` does the I/O and keeps this
// free of Svelte and Tauri imports, so `node --test` runs the tests in `update.test.ts`.

/** The first check waits this long after launch, so it never competes with startup. */
export const FIRST_CHECK_MS = 10_000;
/** Then the app checks this often while it stays open. */
export const CHECK_EVERY_MS = 6 * 60 * 60 * 1000;
/** How long a check may take before it counts as failed. */
export const CHECK_TIMEOUT_MS = 30_000;
/** How long a download may take. An AppImage is about 100 MB, so this allows about 60 KB/s. */
export const DOWNLOAD_TIMEOUT_MS = 30 * 60 * 1000;

export type UpdatePhase =
  /** Nothing to show: no update found, or the user chose Later. */
  | { kind: "none" }
  /** An update waits for the user. `error` says why the last attempt failed, if one did. */
  | { kind: "ready"; version: string; error: string }
  | { kind: "downloading"; version: string; received: number; total: number | null }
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

export const initial: UpdateState = { phase: { kind: "none" }, dismissed: null };

const busy = (s: UpdateState) => s.phase.kind === "downloading" || s.phase.kind === "installing";

/** A check found `version`, newer than the running app. */
export function found(s: UpdateState, version: string): UpdateState {
  if (busy(s) || version === s.dismissed) return s;
  if (s.phase.kind === "ready" && s.phase.version === version) return s;
  return { ...s, phase: { kind: "ready", version, error: "" } };
}

/** A check succeeded and found nothing newer, so a release that was withdrawn stops showing. */
export function upToDate(s: UpdateState): UpdateState {
  return s.phase.kind === "ready" ? { ...s, phase: { kind: "none" } } : s;
}

/** The user chose Later. */
export function later(s: UpdateState): UpdateState {
  return s.phase.kind === "ready" ? { phase: { kind: "none" }, dismissed: s.phase.version } : s;
}

/** The user chose to update. */
export function start(s: UpdateState): UpdateState {
  if (s.phase.kind !== "ready") return s;
  return { ...s, phase: { kind: "downloading", version: s.phase.version, received: 0, total: null } };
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

/** The download finished and its signature checked out. */
export function downloaded(s: UpdateState): UpdateState {
  return s.phase.kind === "downloading" ? { ...s, phase: { kind: "installing", version: s.phase.version } } : s;
}

/** The download, the install or the restart failed. The banner offers the update again. */
export function failed(s: UpdateState, reason: string): UpdateState {
  const p = s.phase;
  if (p.kind !== "downloading" && p.kind !== "installing") return s;
  const why = reason.trim().replace(/\.$/, "") || "unknown error";
  return { ...s, phase: { kind: "ready", version: p.version, error: `The update failed: ${why}.` } };
}

/** Whole percent downloaded, or null while the size is unknown. */
export function percent(received: number, total: number | null): number | null {
  if (!total || total <= 0) return null;
  return Math.min(100, Math.max(0, Math.floor((received / total) * 100)));
}

export function megabytes(bytes: number): string {
  return `${(bytes / 1_000_000).toFixed(1)} MB`;
}

/** The update button. In a room it says that it leaves the room, because the app restarts. */
export function actionLabel(inRoom: boolean): string {
  return inRoom ? "Leave room and restart" : "Restart to update";
}

/** What the screen reader hears when the banner changes. Progress stays on the progress bar. */
export function announcement(p: UpdatePhase, inRoom: boolean): string {
  switch (p.kind) {
    case "none":
      return "";
    case "ready":
      return p.error || `AudioMosh ${p.version} is ready. ${actionLabel(inRoom)}, or choose Later.`;
    case "downloading":
      return `Downloading AudioMosh ${p.version}.`;
    case "installing":
      return `Installing AudioMosh ${p.version}. It restarts in a moment.`;
  }
}
