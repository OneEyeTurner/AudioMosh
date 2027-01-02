/** The host's invites as the UI sees them: metadata only. A link never reaches the webview:
 * Rust makes it and writes it to the clipboard. Times format through `fmt`, which the UI passes
 * as `clock` from invite.ts, so `node --test` runs this file on its own. */

export interface InviteUi { id: number; label: string | null; createdMs: number; expiresMs: number | null; onePerson: boolean; uses: number; approval: boolean }
export interface KnockUi {
  id: number;
  name: string;
  /** The guest's device fingerprint, which its waiting screen shows too. */
  device: string;
  /** null: a Discord friend of the host who asked from their lobby, with no link. */
  invite: number | null;
  /** That friend's name on the host's own Discord friends list, not one the guest chose. null for a knock through a link. */
  friend: string | null;
  inviteLabel: string | null;
  /** null with no link, or if the link's record is gone. */
  inviteCreatedMs: number | null;
  kickedBefore: boolean;
  sameName: boolean;
}
export interface GateUi {
  invites: InviteUi[];
  knocks: KnockUi[];
  /** How many people could not ask because too many wait. It stops at CROWDED_OUT_MOST. */
  crowdedOut: number;
  known: number;
}
export interface LinkSettings { expiresMin: number | null; approval: boolean; onePerson: boolean; label: string }
export interface CopiedUi { id: number; expiresMs: number | null; approval: boolean; onePerson: boolean; discord: boolean }

export const EMPTY_GATE: GateUi = { invites: [], knocks: [], crowdedOut: 0, known: 0 };
/** Each room starts here: approval on, whatever the last room used. */
export const DEFAULT_LINK_SETTINGS: LinkSettings = { expiresMin: 60, approval: true, onePerson: false, label: "" };
export const EXPIRY_OPTIONS: { min: number | null; label: string }[] = [
  { min: 15, label: "15 minutes" },
  { min: 60, label: "1 hour" },
  { min: 480, label: "8 hours" },
  { min: null, label: "Until the room closes" },
];
export const MAX_LABEL = 40;
/** Where the count of people who could not ask stops: this many or more (`MAX_CROWDED_OUT` in Rust). */
export const CROWDED_OUT_MOST = 10;
/** What a screen reader hears once when the line below appears. It has no count, so a count that grows is not read again. */
export const CROWDED_OUT_SAID = "Someone tried to join, but too many others are waiting.";
/** A card that goes keeps its space this long, so the next one does not move under the pointer. */
export const CARD_HOLD_MS = 1000;

/** What the toast says once a link is on the clipboard. */
export function copiedText(c: CopiedUi, fmt: (ms: number) => string): string {
  const head = c.discord ? "Copied for Discord." : "Invite link copied.";
  const when = c.expiresMs === null ? "It works until the room closes" : `It expires at ${fmt(c.expiresMs)}`;
  const who = c.onePerson
    ? c.approval
      ? ", lets one person in, and they must ask to join."
      : ", and lets one person in without asking."
    : c.approval
      ? ", and people must ask to join."
      : ", and anyone with it can join.";
  return `${head} ${when}${who}`;
}

/** A link's name on a card or in the list. */
export function linkName(label: string | null, createdMs: number | null, fmt: (ms: number) => string): string {
  return label ?? (createdMs === null ? "A link that is gone" : `Link made at ${fmt(createdMs)}`);
}

/** The line under the cards for people who could not ask to join, or null when there are none. */
export function crowdedOutLine(n: number): string | null {
  if (n === 0) return null;
  const who = n === 1 ? "1 person" : n < CROWDED_OUT_MOST ? `${n} people` : `${CROWDED_OUT_MOST} or more people`;
  return `${who} tried to join, but too many others are waiting. Admit or deny someone, or turn off a link.`;
}

/** "Ada's link · expires 21:30 · asks you · 2 joined" */
export function linkLine(i: InviteUi, fmt: (ms: number) => string): string {
  const parts = [
    linkName(i.label, i.createdMs, fmt),
    i.expiresMs === null ? "no expiry" : `expires ${fmt(i.expiresMs)}`,
    i.approval ? "asks you" : "lets anyone in",
  ];
  if (i.onePerson) parts.push("one person");
  parts.push(i.uses === 0 ? "nobody yet" : `${i.uses} joined`);
  return parts.join(" · ");
}

/** The invites still live at `now`. The gate marks an expiry only when something else changes. */
export function liveInvites(g: GateUi, now: number): InviteUi[] {
  return g.invites.filter((i) => i.expiresMs === null || i.expiresMs > now);
}

/** A knock card's place. A card that went is a placeholder until `goneAt + CARD_HOLD_MS`. */
export interface Slot { id: number; knock: KnockUi | null; goneAt: number | null; was?: KnockUi }

/** The cards for `knocks`, in the order they first showed. New ones go at the bottom. */
export function settleCards(prev: Slot[], knocks: KnockUi[], now: number): Slot[] {
  const waiting = new Map(knocks.map((k) => [k.id, k]));
  const out: Slot[] = [];
  for (const s of prev) {
    const k = waiting.get(s.id);
    if (k) {
      out.push({ id: s.id, knock: k, goneAt: null });
      waiting.delete(s.id);
    } else if (s.knock !== null) out.push({ id: s.id, knock: null, goneAt: now, was: s.knock });
    else if (s.goneAt !== null && now - s.goneAt < CARD_HOLD_MS) out.push(s);
  }
  for (const k of knocks) if (waiting.has(k.id)) out.push({ id: k.id, knock: k, goneAt: null });
  return out;
}

/** How long until the next placeholder can go, or null when none waits. */
export function nextSettle(slots: Slot[], now: number): number | null {
  const waits = slots.filter((s) => s.knock === null && s.goneAt !== null).map((s) => Math.max(0, (s.goneAt ?? now) + CARD_HOLD_MS - now));
  return waits.length ? Math.min(...waits) : null;
}
