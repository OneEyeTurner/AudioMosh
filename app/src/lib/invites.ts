/** The host's invites as the UI sees them: metadata only. A link never reaches the webview:
 * Rust makes it and writes it to the clipboard. Times format through `fmt`, which the UI passes
 * as `clock` from invite.ts, so `node --test` runs this file on its own. */

export interface InviteUi { id: number; label: string | null; createdMs: number; expiresMs: number | null; onePerson: boolean; uses: number; approval: boolean }
export interface KnockUi {
  id: number;
  name: string;
  /** The guest's device fingerprint, which its waiting screen shows too. */
  device: string;
  invite: number;
  inviteLabel: string | null;
  inviteCreatedMs: number;
  deadlineMs: number;
  kickedBefore: boolean;
  sameName: boolean;
}
export interface GateUi { invites: InviteUi[]; knocks: KnockUi[]; known: number }
export interface LinkSettings { expiresMin: number | null; approval: boolean; onePerson: boolean; label: string }
export interface CopiedUi { id: number; expiresMs: number | null; approval: boolean; onePerson: boolean; discord: boolean }

export const EMPTY_GATE: GateUi = { invites: [], knocks: [], known: 0 };
/** Each room starts here: approval on, whatever the last room used. */
export const DEFAULT_LINK_SETTINGS: LinkSettings = { expiresMin: 60, approval: true, onePerson: false, label: "" };
export const EXPIRY_OPTIONS: { min: number | null; label: string }[] = [
  { min: 15, label: "15 minutes" },
  { min: 60, label: "1 hour" },
  { min: 480, label: "8 hours" },
  { min: null, label: "Until the room closes" },
];
export const MAX_LABEL = 40;
/** A card that goes keeps its space this long, so the next one does not move under the pointer. */
export const CARD_HOLD_MS = 1000;

/** What the toast says once a link is on the clipboard. */
export function copiedText(c: CopiedUi, fmt: (ms: number) => string): string {
  void c;
  void fmt;
  return "";
}

/** A link's name on a card or in the list. */
export function linkName(label: string | null, createdMs: number, fmt: (ms: number) => string): string {
  void label;
  void createdMs;
  void fmt;
  return "";
}

/** "Ada's link · expires 21:30 · asks you · 2 joined" */
export function linkLine(i: InviteUi, fmt: (ms: number) => string): string {
  void i;
  void fmt;
  return "";
}

/** The invites still live at `now`. The gate marks an expiry only when something else changes. */
export function liveInvites(g: GateUi, now: number): InviteUi[] {
  void now;
  return g.invites;
}

/** A knock card's place. A card that went is a placeholder until `goneAt + CARD_HOLD_MS`. */
export interface Slot { id: number; knock: KnockUi | null; goneAt: number | null }

/** The cards for `knocks`, in the order they first showed. New ones go at the bottom. */
export function settleCards(prev: Slot[], knocks: KnockUi[], now: number): Slot[] {
  void prev;
  void now;
  return knocks.map((k) => ({ id: k.id, knock: k, goneAt: null }));
}

/** How long until the next placeholder can go, or null when none waits. */
export function nextSettle(slots: Slot[], now: number): number | null {
  void slots;
  void now;
  return null;
}
