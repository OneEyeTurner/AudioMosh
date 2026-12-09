// Effects on a queued track, as the room holds them. Pure, so `effects.test.ts` runs it in node.
// The limits match `mosh_core::wire` (SPEEDS, MAX_PITCH, MAX_BASS_DB, MAX_REVERB): the room
// refuses more.
import type { Effects } from "./api";

export const SPEED = { min: 50, max: 200, step: 5 } as const;
/** Semitones a pitch set apart from the speed may move either way. */
export const PITCH = { min: -12, max: 12, step: 1 } as const;
export const BASS = { min: 0, max: 12, step: 1 } as const;
export const REVERB = { min: 0, max: 100, step: 5 } as const;

export const NONE: Effects = { speed: 100, pitch: null, bassDb: 0, reverb: 0 };

/** One-click settings. Each replaces them all, so a preset never keeps half of another. */
export const PRESETS: readonly { name: string; effects: Effects }[] = [
  { name: "Nightcore", effects: { speed: 125, pitch: null, bassDb: 0, reverb: 0 } },
  { name: "Slowed + reverb", effects: { speed: 85, pitch: null, bassDb: 0, reverb: 40 } },
  { name: "Bass boost", effects: { speed: 100, pitch: null, bassDb: 9, reverb: 0 } },
];

export const same = (a: Effects, b: Effects) =>
  a.speed === b.speed && a.pitch === b.pitch && a.bassDb === b.bassDb && a.reverb === b.reverb;
export const isNone = (e: Effects) => same(e, NONE);

/** The preset these effects are, if any. */
export const presetOf = (e: Effects) => PRESETS.find((p) => same(p.effects, e))?.name ?? null;

/** Within the room's limits, on whole steps. */
export function valid(e: Effects): boolean {
  const ok = (v: number, r: { min: number; max: number }) => Number.isInteger(v) && v >= r.min && v <= r.max;
  return ok(e.speed, SPEED) && (e.pitch === null || ok(e.pitch, PITCH)) && ok(e.bassDb, BASS) && ok(e.reverb, REVERB);
}

/** The semitones a speed moves the pitch when the pitch moves with it: 125 % is about +3.9. */
export const pitchOfSpeed = (speed: number) => 12 * Math.log2(speed / 100);

/** Semitones with a sign, "+3", "−2.5" or "0", to `digits` places. */
export function semis(n: number, digits = 0): string {
  const v = Number(n.toFixed(digits));
  if (v === 0) return "0";
  return `${v > 0 ? "+" : "\u2212"}${Math.abs(v).toFixed(digits)}`;
}

/** The chip: a preset's name, else what is on ("85% · +6 dB bass · reverb 40%"), or "" for none. */
export function effectsLabel(e: Effects): string {
  const preset = presetOf(e);
  if (preset) return preset;
  const parts: string[] = [];
  if (e.speed !== 100) parts.push(`${e.speed}%`);
  if (e.pitch !== null && e.pitch !== 0) parts.push(`pitch ${semis(e.pitch)}`);
  else if (e.pitch === 0 && e.speed !== 100) parts.push("same pitch");
  if (e.bassDb > 0) parts.push(`+${e.bassDb} dB bass`);
  if (e.reverb > 0) parts.push(`reverb ${e.reverb}%`);
  return parts.join(" · ");
}

/** What a screen reader hears after the title. */
export function effectsWords(e: Effects): string {
  if (isNone(e)) return "";
  const parts: string[] = [];
  if (e.speed !== 100) parts.push(`at ${e.speed}% speed`);
  if (e.pitch !== null && e.pitch !== 0) {
    const n = Math.abs(e.pitch);
    parts.push(`pitch ${e.pitch > 0 ? "up" : "down"} ${n} semitone${n === 1 ? "" : "s"}`);
  } else if (e.pitch === 0 && e.speed !== 100) parts.push("at the same pitch");
  if (e.bassDb > 0) parts.push(`bass boosted ${e.bassDb} decibels`);
  if (e.reverb > 0) parts.push(`reverb ${e.reverb}%`);
  const preset = presetOf(e);
  return preset ? `${preset}: ${parts.join(", ")}` : parts.join(", ");
}

/** How long `ms` of the track takes to play at this speed. */
export const playMs = (ms: number, e: Effects) => Math.floor((ms * 100) / e.speed);

/** One row of the effects chip's tip: an effect that is on, how much, and a word on it. */
export type TipRow = { name: string; value: string; note?: string };

/** What the effects chip's tip lists: the preset's name when the effects are one, and a row for
 * each effect that is on, Loop last. */
export function effectsTip(e: Effects, loop: boolean): { preset: string | null; rows: TipRow[] } {
  const rows: TipRow[] = [];
  if (e.speed !== 100) rows.push({ name: "Speed", value: `${e.speed}%` });
  if (e.pitch === null && e.speed !== 100) rows.push({ name: "Pitch", value: `${semis(pitchOfSpeed(e.speed), 1)} st`, note: "moves with speed" });
  else if (e.pitch === 0 && e.speed !== 100) rows.push({ name: "Pitch", value: "kept", note: "apart from speed" });
  else if (e.pitch) rows.push({ name: "Pitch", value: `${semis(e.pitch)} st` });
  if (e.bassDb > 0) rows.push({ name: "Bass boost", value: `+${e.bassDb} dB` });
  if (e.reverb > 0) rows.push({ name: "Reverb", value: `${e.reverb}%` });
  if (loop) rows.push({ name: "Loop", value: "on" });
  return { preset: presetOf(e), rows };
}
