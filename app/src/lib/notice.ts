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
  lost: boolean;
}

/** "Ada left. Bo is hosting now.", "Lost Ada. Bo is hosting now.", or, for a host that stepped
 * down, "Bo is hosting now." */
export function hostChangedText(e: HostChange): string {
  const now = `${e.toMe ? "You are" : `${iso(e.to)} is`} hosting now.`;
  if (e.from === null) return now;
  return e.lost ? `Lost ${iso(e.from)}. ${now}` : `${iso(e.from)} left. ${now}`;
}
