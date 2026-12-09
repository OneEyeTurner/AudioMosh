// Open and Multi's personal queues and the free stage, as pure rules over the room view. No
// imports, so `node --test` runs it as is.

/** The reserved source a member's queue plays on. */
export const QUEUE_SOURCE = 255;

export interface Key { member: number; source: number }
export interface SpotView {
  me: number;
  mode: { kind: string };
  /** The first seat. */
  stage: Key | null;
  /** Every seat, in Multi. */
  seats?: { key: Key }[];
  members: { idx: number; sources: { id: number; label: string }[] }[];
  queue: { id: number; owner: number; title: string }[];
}

/** Every queue entry that plays now. Mirrors `RoomState::playing_tracks`: the head in Queue mode, in
 * Open mode the first track of the member whose queue holds the stage, and in Multi the first track of
 * each member whose queue holds a seat. */
export function playingTracks(v: SpotView): number[] {
  if (v.mode.kind === "queue") return v.queue.length ? [v.queue[0].id] : [];
  const owners =
    v.mode.kind === "multi"
      ? (v.seats ?? []).filter((s) => s.key.source === QUEUE_SOURCE).map((s) => s.key.member)
      : v.mode.kind === "open" && v.stage?.source === QUEUE_SOURCE
        ? [v.stage.member]
        : [];
  return owners.flatMap((owner) => v.queue.find((q) => q.owner === owner)?.id ?? []);
}

/** Whether my own queue holds a seat or the stage. */
export function myQueueOnStage(v: SpotView): boolean {
  if (v.mode.kind === "multi") return (v.seats ?? []).some((s) => s.key.member === v.me && s.key.source === QUEUE_SOURCE);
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
  return was.source !== QUEUE_SOURCE || mine.entry === null || mine.entry !== playingTracks(prev)[0];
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

export function panelTracks<T extends { owner: number }>(v: { me: number; mode: { kind: string }; queue: T[] }): T[] {
  return v.mode.kind === "queue" ? v.queue : v.queue.filter((q) => q.owner === v.me);
}

export function panelNote(v: SpotView): string | null {
  if (v.mode.kind === "queue") return null;
  const mine = v.queue.some((q) => q.owner === v.me);
  if (v.mode.kind === "multi") return mine ? "Your tracks play when you join the stage." : "Queue songs, then join the stage to play them.";
  if (v.mode.kind === "open") return mine ? "Your tracks play when you take the stage." : "Queue songs, then take the stage to play them.";
  return mine ? "This mode plays no queue. Your tracks wait for Queue, Open or Multi mode." : "Queue mode plays friends' songs in turn. Add files now and they wait for it.";
}

export interface QueueRow { label: string; next: string }

export function queueRow(v: SpotView, member: number): QueueRow | null {
  const published = v.members.find((m) => m.idx === member)?.sources.some((s) => s.id === QUEUE_SOURCE);
  if ((v.mode.kind !== "open" && v.mode.kind !== "multi") || published) return null;
  const tracks = v.queue.filter((q) => q.owner === member);
  if (!tracks.length) return null;
  const n = tracks.length === 1 ? "1 track" : `${tracks.length} tracks`;
  return { label: member === v.me ? `Your queue, ${n}` : `Queue, ${n}`, next: tracks[0].title };
}
