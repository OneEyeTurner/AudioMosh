// Settings, Network and buffer: what the section shows and the sentences it says. Pure, so the
// wording and the numbers are tested with `node --test`. docs/design/hear-with-room.md, section 5.

import type { Settings } from "./settings";

/** Why "Hear it with the room" cannot work on this device right now. `noSound`: AudioMosh's copy
 * or its output is silent, and the engine tries again by itself. `failed`: any reason with no
 * sentence of its own. */
export type HearBlock = "discordShare" | "cannotMove" | "oldMac" | "macos" | "windows" | "notAnApp" | "noSound" | "failed";

/** What the switch is doing: nothing to delay yet, delaying by `heardMs`, or unable to. */
export type HearStatus =
  | { kind: "idle" }
  | { kind: "on"; heardMs: number }
  | { kind: "blocked"; why: HearBlock };

/** `room://hearing`, as `hearing.rs` sends it. */
export type Hearing = Exclude<HearStatus, { kind: "on" }> | { kind: "on"; heardMs: number; atFloor: boolean };

export type BufferChoice = "low" | "balanced" | "smooth";

export type Path = { kind: "direct" } | { kind: "relay"; name: string };

/** The live figures of the stream on stage, as the engine reads them. */
export interface NetworkNow {
  rttMs: number;
  path: Path;
  lostPct: number;
  latePct: number;
  bufferMs: number;
  targetMs: number;
  outputMs: number;
  wireless: boolean;
}

export interface NetworkView {
  hear: boolean;
  status: HearStatus;
  nudgeMs: number;
  /** The nudge asks for earlier than this member's buffer allows. */
  atFloor: boolean;
  buffer: BufferChoice;
  /** `null` while there is nothing to show: outside a room, and everywhere until the app reads these figures. */
  now: NetworkNow | null;
}

export const NUDGE_MIN_MS = -100;
export const NUDGE_MAX_MS = 400;
export const NUDGE_STEP_MS = 10;

export const BUFFERS: { key: BufferChoice; name: string; ms: number; help: string }[] = [
  { key: "low", name: "Low delay", ms: 120, help: "Music reaches you sooner. A weak connection will crackle or drop out." },
  { key: "balanced", name: "Balanced", ms: 200, help: "The default. Rides out ordinary Wi-Fi." },
  { key: "smooth", name: "Smooth", ms: 350, help: "Music reaches you later. Survives a poor connection." },
];

const BLOCKS: Record<HearBlock, string> = {
  discordShare: "Off while a Discord screen share with audio is on: its viewers would hear your music twice. Once the share has ended, turn this off and on.",
  cannotMove: "This player cannot be moved, so AudioMosh cannot quiet it.",
  oldMac: "Needs macOS 14.2 or later.",
  macos: "Not on macOS yet.",
  windows: "Not on Windows yet.",
  notAnApp: "Only for an app you share, not for everything or a device.",
  noSound: "Waiting for sound to play back. Until then you hear your player as usual.",
  failed: "AudioMosh could not quiet your player, so you hear it as usual. To try again, turn this off and on.",
};

/** The reasons no share and no retry can change, so the switch is disabled. Any other leaves it
 * working: off and on is how the user tries again. */
const DEVICE_BLOCKS: HearBlock[] = ["oldMac", "macos", "windows"];
export const switchDisabled = (status: HearStatus): boolean => status.kind === "blocked" && DEVICE_BLOCKS.includes(status.why);

/** What Settings shows. AudioMosh can quiet a player only on Linux so far, and the page says so
 * from the start, not after a try. `os` is empty until the app says which it runs on. */
export function networkView(s: Pick<Settings, "hearWithRoom" | "nudgeMs" | "buffer">, os: string, heard: Hearing): NetworkView {
  const status: Hearing = os === "windows" || os === "macos" ? { kind: "blocked", why: os } : heard;
  return {
    hear: s.hearWithRoom,
    status,
    nudgeMs: s.nudgeMs,
    // Without a copy of my own share there is no extra delay to take back.
    atFloor: status.kind === "on" ? status.atFloor : s.nudgeMs < 0,
    buffer: s.buffer,
    now: null,
  };
}

/** The line under the switch. */
export function hearLine(hear: boolean, status: HearStatus): string {
  if (status.kind === "blocked") return BLOCKS[status.why];
  if (!hear) return "";
  if (status.kind === "on") return `You hear your music ${status.heardMs} ms late.`;
  return "Starts when an app you share is on stage.";
}

export function nudgeText(ms: number): string {
  if (ms === 0) return "No nudge";
  return ms > 0 ? `${ms} ms later` : `${-ms} ms earlier`;
}

export function pathText(path: Path): string {
  return path.kind === "direct" ? "direct" : `through the relay ${path.name}`;
}

/** A share of packets, with one decimal under 10 %. */
export function pctText(pct: number): string {
  if (pct <= 0) return "none";
  if (pct < 0.1) return "under 0.1 %";
  return pct < 10 ? `${pct.toFixed(1)} %` : `${Math.round(pct)} %`;
}
