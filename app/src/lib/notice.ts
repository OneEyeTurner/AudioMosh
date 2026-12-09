// Room notices as plain functions, free of Svelte and Tauri imports, so `node --test` runs the
// tests in `notice.test.ts`.

// First strong isolate and pop directional isolate, built from code points so no bidi
// control sits in the source.
const FSI = String.fromCodePoint(0x2068);
const PDI = String.fromCodePoint(0x2069);

/** Bidi-isolates a peer's name inside a sentence. */
export const iso = (name: string) => FSI + name + PDI;

/** What changed hands, as `room://host-changed` tells it. */
export interface HostChange {
  from: string | null;
  to: string;
  toMe: boolean;
  /** The old host "left", was "lost", or "stayed" in the room as a guest. */
  how: "left" | "lost" | "stayed";
}

/** "Ada left. Bo is hosting now.", "Lost Ada. Bo is hosting now.", or, for a hand-over where the
 * old host stays: "Bo is the host now. You are still in the room." to the one who gave the room,
 * "You're the host now. Ada handed you the room." to the one who got it, "Bo is the host now." to
 * the rest. A host that stepped down without staying hears only who hosts now. */
export function hostChangedText(e: HostChange): string {
  if (e.how === "stayed") {
    if (e.toMe) return `You're the host now.${e.from === null ? "" : ` ${iso(e.from)} handed you the room.`}`;
    return `${iso(e.to)} is the host now.${e.from === null ? " You are still in the room." : ""}`;
  }
  const now = `${e.toMe ? "You are" : `${iso(e.to)} is`} hosting now.`;
  if (e.from === null) return now;
  return e.how === "lost" ? `Lost ${iso(e.from)}. ${now}` : `${iso(e.from)} left. ${now}`;
}

/** What the stage card shows, as far as the Queue-mode line needs it. */
export interface StageSeen {
  mode: string;
  /** What holds the stage: a live share or a queued track, its owner's name, and whether it is mine. */
  onStage: { kind: "live" | "queued"; owner: string; mine: boolean } | null;
  /** How many entries wait in the queue, the head included. */
  queued: number;
}

/** In Queue mode, why the stage holds what it holds: a live share keeps it while the queue is
 * empty and gives it to the queue when someone queues a song. `null` outside Queue mode, and while
 * a queued track plays, which the card already shows. */
export function queueNote(s: StageSeen): string | null {
  if (s.mode !== "queue") return null;
  if (s.onStage?.kind === "live") {
    const whose = s.onStage.mine ? "your" : `${iso(s.onStage.owner)}'s`;
    const until = s.queued > 0 ? "the next song starts" : "someone queues a song";
    return `Queue mode: playing ${whose} audio until ${until}.`;
  }
  if (s.onStage) return null;
  return s.queued > 0
    ? "Queue mode: waiting for the next song to start."
    : "Queue mode: queue a song or share some audio to start the stage.";
}

/** Another member favorited my song on stage, as `room://loved` tells it. */
export interface Loved {
  name: string;
  title: string;
}

/** "Ada loved Night Drive", both isolated: the name is a peer's, the title a player's. */
export const lovedText = (e: Loved) => `${iso(e.name)} loved ${iso(e.title)}`;
