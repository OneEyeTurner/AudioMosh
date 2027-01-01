// Settings, Network and buffer: what the section shows and the sentences it says. Pure, so the
// wording and the numbers are tested with `node --test`. docs/design/hear-with-room.md, section 5.

/** Why "Hear it with the room" cannot work on this device right now. */
export type HearBlock = "discordShare" | "cannotMove" | "oldMac" | "windows" | "notAnApp";

/** What the switch is doing: nothing to delay yet, delaying by `heardMs`, or unable to. */
export type HearStatus =
  | { kind: "idle" }
  | { kind: "on"; heardMs: number }
  | { kind: "blocked"; why: HearBlock };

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
  /** `null` outside a room. */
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
  discordShare: "Off while a Discord screen share with audio is on: its viewers would hear your music twice.",
  cannotMove: "This player cannot be moved, so AudioMosh cannot quiet it.",
  oldMac: "Needs macOS 14.2 or later.",
  windows: "Not on Windows yet.",
  notAnApp: "Only for an app you share, not for everything or a device.",
};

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

export function clampNudge(ms: number): number {
  const stepped = Math.round(ms / NUDGE_STEP_MS) * NUDGE_STEP_MS;
  return Math.min(NUDGE_MAX_MS, Math.max(NUDGE_MIN_MS, stepped));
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
