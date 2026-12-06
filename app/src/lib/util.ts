import type { KeyView, RoomView } from "./api";

export const sameKey = (a: KeyView | null | undefined, m: number, s: number) =>
  !!a && a.member === m && a.source === s;

export const keyOf = (m: number, s: number) => `${m}:${s}`;

/** Avatar hue from the first 8 hex chars of the PeerId. */
export function hueOf(peer: string): number {
  const n = parseInt(peer.slice(0, 8), 16);
  return Number.isFinite(n) ? n % 360 : 0;
}

export function initials(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean);
  const letters = words.length > 1 ? [words[0], words[1]] : [words[0] ?? "?"];
  return letters.map((w) => Array.from(w)[0]).join("").toUpperCase();
}

/** Tickets are secrets: only the prefix and the last 4 characters ever reach the DOM text. */
export function maskTicket(t: string): string {
  return `${t.startsWith("mosh1") ? "mosh1" : ""}••••••••${t.slice(-4)}`;
}

export function fmtDuration(ms: number | null): string {
  if (ms === null) return "–";
  const s = Math.round(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export function fmtTurn(ms: number): string {
  const s = Math.round(ms / 1000);
  return s >= 60 && s % 60 === 0 ? `${s / 60} min` : `${s} s`;
}

export const KIND_LABEL = { apps: "Apps", system: "Everything", device: "Device", file: "File" } as const;

export function findMember(v: RoomView | null, idx: number) {
  return v?.members.find((m) => m.idx === idx);
}
