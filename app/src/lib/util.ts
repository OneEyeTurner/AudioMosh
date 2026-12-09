import type { KeyView, RoomView } from "./api";

export const sameKey = (a: KeyView | null | undefined, m: number, s: number) =>
  !!a && a.member === m && a.source === s;

export const keyOf = (m: number, s: number) => `${m}:${s}`;

/** The reserved source of a member's queued playback. It is not something the member shares. */
export const QUEUE_SOURCE = 255;

/** Extensions the file dialog offers. The engine decides what it can really decode. The Linux
 * (GTK) dialog matches them case-sensitively, so each comes as wav, WAV and Wav. */
// shortcut: other casings such as .mP3 stay hidden in the Linux dialog (a drop still takes them), list every casing if users hit one.
export const AUDIO_EXTENSIONS = ["wav", "flac", "mp3", "ogg", "oga", "m4a", "mp4"].flatMap((e) => [e, e.toUpperCase(), e[0].toUpperCase() + e.slice(1)]);

/** A track's length. Whole seconds, floored like `fmtElapsed`, so a finished track reads 1:01 of 1:01. */
export function fmtDuration(ms: number | null): string {
  if (ms === null) return "–";
  return fmtElapsed(ms);
}

/** Time played so far, in whole seconds, so it never runs ahead of the track. */
export const fmtElapsed = (ms: number) => clock(Math.floor(ms / 1000));
export const fmtMegabytes = (bytes: number) => `${(bytes / 1048576).toFixed(1)} MB`;

const clock = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;

export function fmtTurn(ms: number): string {
  const s = Math.round(ms / 1000);
  return s >= 60 && s % 60 === 0 ? `${s / 60} min` : `${s} s`;
}

export const KIND_LABEL = { apps: "Apps", system: "Everything", device: "Device", file: "File" } as const;
export const MODE_LABEL = { open: "Open", elected: "Elected", roundRobin: "Round robin", queue: "Queue" } as const;
/** The mode in one line, for the top bar's menu and a guest's tooltip. */
export const MODE_RULE = {
  open: "Anyone puts a share on stage",
  elected: "The most votes hold the stage",
  roundRobin: "Each member plays in turn",
  queue: "Queued songs play in turn, one each",
} as const;

export function findMember(v: RoomView | null, idx: number) {
  return v?.members.find((m) => m.idx === idx);
}
