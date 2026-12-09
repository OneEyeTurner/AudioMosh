import type { LatencyView, Level } from "./api";
import { iso } from "./notice.ts";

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

/** The bars' accessible name: the figure, what it measures and the level, so color is never the only signal. */
export function latencyName(l: LatencyView): string {
  return l.ownMs === null ? `${l.heardMs} ms network delay to the host, ${l.level}` : `${l.heardMs} ms to hear the host, ${l.level}`;
}

/** The bars' title: who hears the host when, and what the number holds and leaves out. */
export function latencyTitle(l: LatencyView, name: string, you: boolean): string {
  if (l.ownMs === null) {
    return `Network delay to the host: ${l.networkMs} ms one way. ${you ? "Your build does not report your" : "Their build does not report its"} buffer, so ${you ? "you hear" : "they hear"} the host later than this.`;
  }
  return `${you ? "You hear" : `${iso(name)} hears`} the host ${l.heardMs} ms after it sends: ${l.networkMs} ms on the network, ${l.ownMs} ms in ${you ? "your" : "their"} buffer and speakers.`;
}
