import type { HandoffPolicy, Held, SourceKind, SourceView } from "./api";

// stopped: still listed in the room. ended: no longer listed. A listed id whose record is not live is a reuse.
export type ShareState = "live" | "stopped" | "ended";
export interface MyShare { id: number; label: string; kind: SourceKind; state: ShareState; reason: string }
/** A live share's "When someone else takes the stage" and what it holds. */
export interface ShareHandoff { policy: HandoffPolicy; held: Held }

/** My share rows, and by source id the settings of each share the engine runs. */
export interface ShareBook {
  shares: MyShare[];
  handoff: Record<number, ShareHandoff>;
  showPlaying: Record<number, boolean>;
}

/** Brings my rows in line with the sources the room lists for me, the queue left out. A row the
 * room stops listing ends but keeps its settings, since the engine may still run the share: after I
 * rejoin under a new index, the room lists my sources only once I restate them, and the hand-off
 * goes on through that gap. A share's settings go when it stops (`settleShare`). */
export function syncShares(book: ShareBook, mine: readonly SourceView[]) {
  for (const s of mine) {
    const r = book.shares.find((x) => x.id === s.id);
    if (!r) book.shares.push({ id: s.id, label: s.label, kind: s.kind, state: "live", reason: "" });
    else if (r.state === "ended") Object.assign(r, { label: s.label, kind: s.kind, state: "live", reason: "" });
    else Object.assign(r, { label: s.label, kind: s.kind });
  }
  for (const r of book.shares) {
    if (mine.some((s) => s.id === r.id)) continue;
    if (r.state === "live") r.reason ||= "Ended";
    r.state = "ended";
  }
}

/** A share the user or the engine stopped. `listed`: the room still lists it. */
export function settleShare(book: ShareBook, r: MyShare, reason: string, listed: boolean) {
  if (r.state === "live") r.state = listed ? "stopped" : "ended";
  r.reason = reason;
  delete book.handoff[r.id];
  delete book.showPlaying[r.id];
}
