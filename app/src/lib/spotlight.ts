// Open mode's personal queues and the free stage, as pure rules over the room view. No imports,
// so `node --test` runs it as is.

/** The reserved source a member's queue plays on. */
export const QUEUE_SOURCE = 255;

export interface Key { member: number; source: number }
export interface SpotView {
  me: number;
  mode: { kind: string };
  stage: Key | null;
  members: { idx: number; sources: { id: number; label: string }[] }[];
  queue: { id: number; owner: number }[];
}

/** The queue entry that plays now: the head in Queue mode, and in Open mode the first track of
 * the member whose queue holds the stage. Mirrors `RoomState::current_track`. */
export function currentTrack(v: SpotView): number | null {
  if (v.mode.kind === "queue") return v.queue[0]?.id ?? null;
  if (v.mode.kind !== "open" || v.stage?.source !== QUEUE_SOURCE) return null;
  const owner = v.stage.member;
  return v.queue.find((q) => q.owner === owner)?.id ?? null;
}

/** Whether my own queue holds the stage. */
export function myQueueOnStage(v: SpotView): boolean {
  return v.stage?.member === v.me && v.stage.source === QUEUE_SOURCE;
}

/** What I last did that can empty the stage: the queue entry I skipped or removed, and the member
 * I kicked. */
export interface MyEnds { entry: number | null; kicked: number | null }
export const NO_ENDS: MyEnds = { entry: null, kicked: null };

/** Whether this view starts an empty spell that gets the spotlight toast: Open mode, and the
 * stage just went empty after something held it. Not for me when my own action emptied it: I
 * stopped my share, kicked the member on stage, or skipped or removed the last track of someone
 * else's queue on stage. A queue that ran out tells its owner, whoever ended its last track. A
 * view that is still empty starts nothing, so the toast shows once per spell. */
export function spotlightFreed(prev: SpotView | null, next: SpotView, mine: MyEnds = NO_ENDS): boolean {
  if (next.mode.kind !== "open" || next.stage || !prev?.stage) return false;
  const was = prev.stage;
  if (was.member === next.me) return was.source === QUEUE_SOURCE;
  if (was.member === mine.kicked) return false;
  return was.source !== QUEUE_SOURCE || mine.entry === null || mine.entry !== currentTrack(prev);
}

/** What "Take the stage" does for me: my first live share, else my queue if it has tracks, else
 * the Share sheet. */
export type Claim = { kind: "share"; source: number; label: string } | { kind: "queue" } | { kind: "sheet" };

export function claimFor(v: SpotView): Claim {
  const share = v.members.find((m) => m.idx === v.me)?.sources.find((s) => s.id !== QUEUE_SOURCE);
  if (share) return { kind: "share", source: share.id, label: share.label };
  if (v.queue.some((q) => q.owner === v.me)) return { kind: "queue" };
  return { kind: "sheet" };
}

/** The button's accessible name, which says what a press does. */
export function claimLabel(c: Claim): string {
  if (c.kind === "share") return `Take the stage with ${c.label}`;
  if (c.kind === "queue") return "Take the stage with your queue";
  return "Share audio to take the stage";
}

/** The queue panel's line in Open mode, or `null` elsewhere. */
export function openQueueNote(v: SpotView): string | null {
  if (v.mode.kind !== "open") return null;
  if (v.queue.some((q) => q.owner === v.me)) return "Your tracks play when you take the stage.";
  if (v.queue.length) return "Each friend's tracks play when they take the stage.";
  return "Queue songs, then take the stage to play them.";
}
