// The members who love the song on stage. The host keeps each member's `lovesCurrent` flag for the
// play on stage only. Their aliens dance while it holds, after a short cheer when it comes on.
import type { Mood } from "./avatar";

/** How long an alien cheers when its member starts to love the song on stage, in ms. */
export const CHEER_MS = 1400;
/** The most cheers, and the most flags that are on, this window remembers, so a long room keeps
 * bounded sets. */
export const MAX_CHEERS_KEPT = 512;

/** What a member's alien does: dances while its member loves the song on stage, cheering first, and
 * bobs gently along when it does not but the room has won it over (`wonOver` in `feelings.ts`). */
export const moodOf = (loves: boolean, cheering: boolean, won = false): Mood =>
  loves ? (cheering ? "cheer" : "dance") : won ? "bob" : "idle";

/** Who has cheered for which song on stage in this window. With one song on stage an alien cheers
 * once per song, even when its flag goes off and on again or the stage comes back to the song. In
 * Multi the page cannot tell which seat a flag is for, so the alien cheers each time the flag turns
 * on; the host's `MAX_FLAG_CHANGES` bounds how often that can happen while the plays on stage stay
 * the same. A flag that stays on as the room leaves Multi marks the song without a second cheer. */
export class Cheers {
  #seen = new Set<string>();
  /** Each peer whose flag is on, as `cheer` last saw it, with the song it was on for: null in Multi.
   * A Map keeps its insertion order, so the first entry is the one seen longest ago. */
  #on = new Map<string, string | null>();

  /** True when `peer`'s alien cheers. `play` names the song its flag is for, or is null when the
   * flag can be for any of several songs: the alien then cheers each time the flag turns on. */
  cheer(peer: string, loves: boolean, play: string | null): boolean {
    // Undefined when the flag was off.
    const was = this.#on.get(peer);
    this.#on.delete(peer);
    if (!loves) return false;
    if (this.#on.size >= MAX_CHEERS_KEPT) this.#on.delete(this.#on.keys().next().value as string);
    this.#on.set(peer, play);
    if (play === null) return was === undefined;
    const fresh = this.first(peer, play);
    // On since Multi, where it cheered: the song had its cheer.
    return fresh && was !== null;
  }

  /** True the first time `peer` starts to love the song `play` names. "" for `play` means no song. */
  first(peer: string, play: string): boolean {
    if (!play) return false;
    const key = `${peer}\u001f${play}`;
    if (this.#seen.has(key)) return false;
    // A Set keeps its insertion order, so the first key is the oldest.
    if (this.#seen.size >= MAX_CHEERS_KEPT) this.#seen.delete(this.#seen.values().next().value as string);
    this.#seen.add(key);
    return true;
  }

  clear() {
    this.#seen.clear();
    this.#on.clear();
  }
}
