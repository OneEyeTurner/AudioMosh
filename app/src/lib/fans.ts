// The members who love the song on stage. The host keeps each member's `lovesCurrent` flag for the
// play on stage only. Their aliens dance while it holds, after a short cheer when it comes on.
import type { Mood } from "./avatar";

/** How long an alien cheers when its member starts to love the song on stage, in ms. */
export const CHEER_MS = 1400;
/** The most cheers this window remembers, so a long room keeps a bounded set. */
export const MAX_CHEERS_KEPT = 512;

/** What a member's alien does: dances while its member loves the song on stage, cheering first, and
 * bobs gently along when it does not but the room has won it over (`wonOver` in `feelings.ts`). */
export const moodOf = (loves: boolean, cheering: boolean, won = false): Mood =>
  loves ? (cheering ? "cheer" : "dance") : won ? "bob" : "idle";

/** Who has cheered for which song on stage in this window, so an alien cheers once per song, even
 * when its flag goes off and on again or the stage comes back to the song. */
export class Cheers {
  #seen = new Set<string>();
  /** Each peer's flag as `cheer` last saw it. */
  #on = new Map<string, boolean>();

  /** True when `peer`'s alien cheers. `play` names the song its flag is for, or is null when the
   * flag can be for any of several songs: the alien then cheers each time the flag turns on. */
  cheer(peer: string, loves: boolean, play: string | null): boolean {
    const was = this.#on.get(peer) ?? false;
    this.#on.set(peer, loves);
    if (!loves) return false;
    return play === null ? !was : this.first(peer, play);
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
