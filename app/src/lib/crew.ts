import { QUEUE_SOURCE } from "./util.ts";

interface Member { idx: number; name: string; sources: readonly { id: number; label: string }[] }

const and = (words: string[]) => (words.length < 2 ? (words[0] ?? "") : `${words.slice(0, -1).join(", ")} and ${words[words.length - 1]}`);

const shares = (m: Member) => m.sources.filter((s) => s.id !== QUEUE_SOURCE);

/** Each member's line in Everyone here: "Sharing Cider · 2 queued", or "Not sharing". */
export function crewLine(m: Member, queue: readonly { owner: number }[]): string {
  const labels = shares(m).map((s) => s.label);
  const queued = queue.filter((e) => e.owner === m.idx).length;
  const parts = [labels.length ? `Sharing ${and(labels)}` : "", queued ? `${queued} queued` : ""].filter(Boolean);
  return parts.join(" · ") || "Not sharing";
}

/** Why a friend has no row in Ready to play: they share nothing and queue nothing. */
export function quietNote(members: readonly Member[], queue: readonly { owner: number }[], me: number): string | null {
  const quiet = members.filter((m) => m.idx !== me && !shares(m).length && !queue.some((e) => e.owner === m.idx)).map((m) => m.name);
  if (!quiet.length) return null;
  const one = quiet.length === 1;
  return `${and(quiet)} ${one ? "has" : "have"} nothing to play, so they have no ${one ? "row" : "rows"} in Ready to play.`;
}
