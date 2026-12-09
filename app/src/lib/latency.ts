import type { LatencyView, Level } from "./api";

const LEVELS: readonly Level[] = ["good", "fair", "poor"];

/** The bars lit for each level: the signal besides color. */
export const LIT: Record<Level, number> = { good: 3, fair: 2, poor: 1 };

const ms = (v: unknown): v is number => typeof v === "number" && Number.isInteger(v) && v >= 0 && v <= 65535;

/** `room://latency` as the members list reads it: at most one row per member, and none that does not parse. */
export function parseLatency(raw: unknown): LatencyView[] {
  if (!Array.isArray(raw)) return [];
  const by = new Map<number, LatencyView>();
  for (const e of raw.slice(0, 64)) {
    if (!e || typeof e !== "object") continue;
    const { member, heardMs, level, networkMs, ownMs } = e as Record<string, unknown>;
    if (typeof member !== "number" || !Number.isInteger(member) || member < 0 || member > 255) continue;
    if (!ms(heardMs) || !ms(networkMs) || !(ownMs === null || ms(ownMs))) continue;
    if (!LEVELS.includes(level as Level)) continue;
    by.set(member, { member, heardMs, level: level as Level, networkMs, ownMs });
  }
  return [...by.values()];
}

/** The counter: the figure the bars show, marked `net` when it is the network delay alone. */
export function latencyCounter(l: LatencyView): string {
  return l.ownMs === null ? `net ${l.heardMs} ms` : `${l.heardMs} ms`;
}

/** The bars' accessible name and title: the figure, what it measures, the level, so color is never the only signal,
 * and its parts, so no one needs a pointer to read them. */
export function latencyName(l: LatencyView, you: boolean): string {
  if (l.ownMs === null) {
    return `${l.heardMs} ms network delay to the host, ${l.level}. ${you ? "You report" : "They report"} no buffer delay, so ${you ? "you hear" : "they hear"} the host later than this`;
  }
  return `${l.heardMs} ms to hear the host, ${l.level}: ${l.networkMs} ms on the network and ${l.ownMs} ms in ${you ? "your" : "their"} buffer and speakers`;
}
