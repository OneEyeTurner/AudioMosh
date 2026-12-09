import { playingTracks, type SpotView } from "./spotlight.ts";

/** The first protocol whose host takes `MoveQueued`: `audiomosh/29`. A page on an older host
 * shows no grips (`RoomView.hostSpeaks`). */
export const MOVE_SINCE = 29;

/** The entries no move may touch, as the host's `playing_tracks` has them: in Queue mode the head,
 * seated or still waiting for its owner to start it, and in the other modes each seat's entry. */
export function pinned(v: SpotView): number[] {
  return v.mode.kind === "queue" ? v.queue.slice(0, 1).map((e) => e.id) : playingTracks(v);
}

export interface Movable { id: number; owner: number }

/** The queue after `id` takes `to`'s place, as `mosh_core`'s `MoveQueued` makes it. Between two
 * entries of one owner the owner's entries trade places and every place keeps its owner. Between
 * two owners' entries the entry goes to `to`'s place and the ones between shift by one. An id the
 * queue does not hold changes nothing. */
export function moved<T extends Movable>(queue: T[], id: number, to: number): T[] {
  const at = queue.findIndex((e) => e.id === id);
  const dest = queue.findIndex((e) => e.id === to);
  const out = queue.slice();
  if (at < 0 || dest < 0 || at === dest) return out;
  const owner = queue[at].owner;
  if (queue[dest].owner === owner) {
    const places = queue.flatMap((e, i) => (e.owner === owner ? [i] : []));
    const mine = places.map((i) => queue[i]);
    const [entry] = mine.splice(places.indexOf(at), 1);
    mine.splice(places.indexOf(dest), 0, entry);
    places.forEach((place, i) => {
      out[place] = mine[i];
    });
  } else {
    const [entry] = out.splice(at, 1);
    out.splice(dest, 0, entry);
  }
  return out;
}

/** The entries of `list` (shown order) whose place `id` may take, `id` itself included as "stay":
 * the same owner's when `me` owns `id` or is the host, any member's when `me` is the host. Never a
 * playing entry, nor one at or before a playing entry in `list`: no move may change what plays.
 * Empty when `me` may not move `id`, or it plays. */
export function targets(list: Movable[], id: number, me: number, host: number, playing: number[]): number[] {
  const self = list.find((e) => e.id === id);
  if (!self || playing.includes(id) || (self.owner !== me && me !== host)) return [];
  const floor = Math.max(-1, ...list.flatMap((e, i) => (playing.includes(e.id) ? [i] : [])));
  return list
    .filter((e, i) => e.id === id || (i > floor && (e.owner === self.owner || me === host)))
    .map((e) => e.id);
}
