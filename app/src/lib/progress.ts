// How far the song on stage has played, as this window draws it. See docs/design/song-progress.md.
import type { ProgressView } from "./api";

/** A share's progress as this window holds it: the room's, in heard time, and when it arrived
 * here (`since`, on `performance.now()`). The room sends a change at most every 2 s, so the line
 * runs on from the last one. */
export type Heard = { atMs: number; lengthMs: number; paused: boolean; since: number };

export const heard = (p: ProgressView, since: number): Heard => ({ atMs: p.atMs, lengthMs: p.lengthMs, paused: p.paused, since });

/** Where the play stands at `now`: it runs on from its arrival unless paused, and stops at the end. */
export function heardAt(h: Heard, now: number): number {
  return h.paused ? h.atMs : Math.min(h.lengthMs, h.atMs + Math.max(0, now - h.since));
}

/** The time left from `at`, counted from the whole seconds played, so the time played and the
 * time left always add up to the length. */
export const leftMs = (at: number, length: number) => Math.max(0, length - Math.floor(at / 1000) * 1000);

/** How far a key moves the play on the scrubber: arrows 5 s, Page Up and Page Down 30 s. */
const STEPS: Readonly<Record<string, number>> = { ArrowLeft: -5000, ArrowDown: -5000, ArrowRight: 5000, ArrowUp: 5000, PageDown: -30_000, PageUp: 30_000 };

/** Where `key` moves the play from `at`, or null for a key the scrubber leaves to the browser. */
export function keyTo(key: string, at: number, length: number): number | null {
  const d = STEPS[key];
  return d === undefined ? null : Math.min(length, Math.max(0, Math.round(at + d)));
}
