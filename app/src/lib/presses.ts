// The stage bar's media keys: what a press shows while the room answers it. No Svelte, no Tauri,
// so `npm test` runs it. Times are `performance.now()` milliseconds.
import type { KeyView } from "./api";

/** A media key on a live share's player, as the Rust side names it. */
export type MediaKey = "next" | "previous" | "playPause";

/** `room://pressed`: how a press from this window went. `message` says why it did not happen. */
export interface PressedEvent { key: KeyView; action: MediaKey; message: string | null }

/** The host answers "The player did not answer." 8 s after a press. Past this no answer will
 * come, such as when the host changed meanwhile, so the bar stops waiting on its own. */
export const PRESS_WAIT_MS = 10_000;
/** How long a key that went through shows its tick. */
export const DONE_MS = 1_500;
export const NO_ANSWER = "The player did not answer.";

/** The last press from this window: waiting for its answer, or done a moment ago. */
export interface Press { state: "waiting" | "done"; key: string; action: MediaKey; at: number }

export const LABELS: Record<MediaKey, string> = { previous: "Previous", playPause: "Play or pause", next: "Next" };

/** Where the focus goes when the key that held it, at `at` in the row, is gone and `left` keys
 * stay: the key now at its place, else the last key, or null for none. */
export function refocusAt(at: number, left: number): number | null {
  return left === 0 ? null : Math.min(at, left - 1);
}

/** What can take the keyboard focus, as an element can. */
export interface Focusable {
  focus(options?: { preventScroll?: boolean }): void;
}

/** Gives the focus back when the key that held it, at `at` in the row, is gone and `keys` stay:
 * to the key [`refocusAt`] names, else the bar, else the stage heading. A compact bar with nothing
 * left in it hides, and a hidden element takes no focus. `active` says what holds the focus. It
 * scrolls only when `shown`, a focus the keyboard showed (`:focus-visible`): a clicked key keeps
 * the focus too, and the heading's would scroll the room away from the mouse. */
export function refocus(at: number, shown: boolean, keys: Focusable[], bar: Focusable, heading: Focusable | null, active: () => unknown): void {
  const options = { preventScroll: !shown };
  const to = refocusAt(at, keys.length);
  const first = to === null ? bar : keys[to];
  first.focus(options);
  if (active() !== first) heading?.focus(options);
}

export function keyId(k: KeyView): string {
  return `${k.member}:${k.source}`;
}

export function started(key: KeyView, action: MediaKey, now: number): Press {
  return { state: "waiting", key: keyId(key), action, at: now };
}

/** `e` against the press waiting for it. A press that went through shows its tick; one that did
 * not ends with `message`. An answer nothing waits for changes nothing and says nothing. */
export function answered(p: Press | null, e: PressedEvent, now: number): { press: Press | null; message: string | null } {
  if (p?.state !== "waiting" || p.key !== keyId(e.key) || p.action !== e.action) return { press: p, message: null };
  if (e.message !== null) return { press: null, message: e.message };
  return { press: { ...p, state: "done", at: now }, message: null };
}

/** The press at `now`: a tick ends after `DONE_MS`, and a wait gives up after `PRESS_WAIT_MS`. */
export function settled(p: Press | null, now: number): { press: Press | null; message: string | null } {
  if (p?.state === "waiting" && now >= p.at + PRESS_WAIT_MS) return { press: null, message: NO_ANSWER };
  if (p?.state === "done" && now >= p.at + DONE_MS) return { press: null, message: null };
  return { press: p, message: null };
}

/** The host changed: a press still waiting will get no answer, so it ends now. */
export function hostLeft(p: Press | null): { press: Press | null; message: string | null } {
  if (p?.state === "waiting") return { press: null, message: NO_ANSWER };
  return { press: p, message: null };
}

/** What a screen reader hears about the bar's last press of `key`'s share. */
export function pressStatus(p: Press | null, key: KeyView): string {
  if (!p || p.key !== keyId(key)) return "";
  return p.state === "waiting" ? `${LABELS[p.action]}: waiting for the player.` : `${LABELS[p.action]}: done.`;
}
