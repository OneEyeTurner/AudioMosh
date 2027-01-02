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

/** The way to the host and back. `down`: between hosts, or not measured yet. */
export type Trip = { kind: "hosting" } | { kind: "down" } | { kind: "direct"; rttMs: number } | { kind: "relay"; rttMs: number; name: string };

/** The packets of the last 10 seconds, in percent. */
export interface Loss {
  lostPct: number;
  latePct: number;
}

/** `room://network`, as `network.rs` sends it. What the engine cannot tell is null. */
export interface NetworkNow {
  trip: Trip;
  /** The stream on stage that AudioMosh plays to me. `loss` is null while it has just started. */
  heard: { loss: Loss | null; bufferMs: number; targetMs: number } | null;
  outputMs: number | null;
  /** The output is a Bluetooth one. */
  wireless: boolean | null;
}

export interface NetworkView {
  hear: boolean;
  status: HearStatus;
  nudgeMs: number;
  /** The nudge asks for earlier than this member's buffer allows. */
  atFloor: boolean;
  buffer: BufferChoice;
  /** `null` outside a room, and until the room's first reading. */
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
export function networkView(s: Pick<Settings, "hearWithRoom" | "nudgeMs" | "buffer">, os: string, heard: Hearing, now: NetworkNow | null): NetworkView {
  const status: Hearing = os === "windows" || os === "macos" ? { kind: "blocked", why: os } : heard;
  return {
    hear: s.hearWithRoom,
    status,
    nudgeMs: s.nudgeMs,
    // Without a copy of my own share there is no extra delay to take back.
    atFloor: status.kind === "on" ? status.atFloor : s.nudgeMs < 0,
    buffer: s.buffer,
    now,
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

const ms = (v: unknown): v is number => typeof v === "number" && Number.isInteger(v) && v >= 0 && v <= 65535;
const pct = (v: unknown): v is number => typeof v === "number" && v >= 0 && v <= 100;
type Raw = Record<string, unknown>;
const raw = (v: unknown): Raw => (v && typeof v === "object" ? (v as Raw) : {});

function parseTrip(v: unknown): Trip {
  const { kind, rttMs, name } = raw(v);
  if (kind === "hosting") return { kind };
  if (kind === "direct" && ms(rttMs)) return { kind, rttMs };
  if (kind === "relay" && ms(rttMs) && typeof name === "string") return { kind, rttMs, name };
  return { kind: "down" };
}

/** `room://network` as the page reads it: a figure that does not parse is one the engine does not have. */
export function parseNetwork(v: unknown): NetworkNow | null {
  if (!v || typeof v !== "object") return null;
  const { trip, heard, outputMs, wireless } = v as Raw;
  const { loss, bufferMs, targetMs } = raw(heard);
  const { lostPct, latePct } = raw(loss);
  return {
    trip: parseTrip(trip),
    heard: ms(bufferMs) && ms(targetMs) ? { loss: pct(lostPct) && pct(latePct) ? { lostPct, latePct } : null, bufferMs, targetMs } : null,
    outputMs: ms(outputMs) ? outputMs : null,
    wireless: typeof wireless === "boolean" ? wireless : null,
  };
}

/** The line for the way to the host. The engine cuts the trip to whole ms, so 0 is under 1. */
export function tripText(trip: Trip): string {
  if (trip.kind === "hosting") return "You host this room, so there is no trip to measure.";
  if (trip.kind === "down") return "There is no connection to the host to measure right now.";
  const time = trip.rttMs === 0 ? "Under 1 ms" : `${trip.rttMs} ms`;
  if (trip.kind === "direct") return `${time}, direct`;
  return `${time}, ${trip.name ? `through the relay ${trip.name}` : "through a relay"}`;
}

export const NOTHING_HEARD = "AudioMosh is not playing the stage to you right now.";
export const NO_DEVICE = "AudioMosh is not playing to a device.";

/** A share of packets, with one decimal under 10 %, or null while none are counted yet. */
export function pctText(pct: number | null): string {
  if (pct === null) return "Counting";
  if (pct <= 0) return "none";
  if (pct < 0.1) return "under 0.1 %";
  return pct < 10 ? `${pct.toFixed(1)} %` : `${Math.round(pct)} %`;
}
