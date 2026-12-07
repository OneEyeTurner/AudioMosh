/** The lobby's recent rooms, as Rust lists them: a room id, names and a time. No ticket, no
 * invite and no secret: Rejoin works on this device's key. */

export interface RecentRoom {
  room: string;
  /** Who hosted when this device was last in the room. A peer's words. */
  host: string;
  hostWasMe: boolean;
  /** The other members, the host first. Peers' words. */
  others: string[];
  atMs: number;
}

/** The members to name after the room's title, which already names the host: at most `max`, and
 * how many more there were. */
export function company(r: RecentRoom, max = 3): { names: string[]; more: number } {
  const rest = r.hostWasMe ? r.others : r.others.slice(1);
  return { names: rest.slice(0, max), more: Math.max(0, rest.length - max) };
}
