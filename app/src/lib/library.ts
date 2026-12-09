// The library panel's pure rules: sizes, dates, search, sort and what to remove past the limit.
// The Rust side owns the index and every file (`app/src-tauri/src/library.rs`). This module has no
// Svelte or Tauri imports, so `node --test` runs `library.test.ts`.

/** One entry as `library_list` returns it. Titles, artists and file names are the user's own or
 * a site's words: draw them isolated. */
export interface LibraryEntry {
  id: number;
  title: string;
  artist: string | null;
  durationMs: number | null;
  /** The size on disk now, else the size last seen. */
  bytes: number;
  addedMs: number;
  playedMs: number | null;
  kind: "download" | "local";
  /** "YouTube", a link's host, or "File". Never the link. */
  source: string;
  /** A local file's own name, never its folder. */
  fileName: string | null;
  /** The file is gone, or is no longer a regular file. */
  missing: boolean;
  /** A download's link id, shared with `QueueView.keepKey`. Never the link. Null for a file. */
  linkKey: string | null;
}

export interface LibraryView {
  /** The newest first. */
  entries: LibraryEntry[];
  /** Every entry whose file is there. */
  totalBytes: number;
  /** The saved downloads whose file is there: what the limit counts. */
  downloadBytes: number;
  /** Downloads can be saved: there is a folder and the index saves. */
  canKeep: boolean;
  /** What went wrong, once. */
  notice: string | null;
  /** The changes Rust saved before it took this list: a lower number is an older list. */
  generation: number;
}

export const EMPTY_LIBRARY: LibraryView = { entries: [], totalBytes: 0, downloadBytes: 0, canKeep: true, notice: null, generation: 0 };

/** Whether `next` may replace `shown`: answers can arrive out of order, so an older list never
 * replaces a newer one. The same generation is the same entries with sizes read again. */
export const replaces = (shown: LibraryView | null, next: LibraryView) => shown === null || next.generation >= shown.generation;

/** The limits Settings offers for saved downloads, in GB of 1024 MiB. */
export const CAP_OPTIONS = [1, 2, 5, 10] as const;
const GB = 1024 ** 3;
export const capBytes = (gb: number) => gb * GB;

const UNITS = ["KB", "MB", "GB", "TB"] as const;

/** A size in B, KB, MB, GB or TB of 1024: one decimal under 10, none above. A size that would
 * round to 1024 of one unit reads as 1.0 of the next. */
export function fmtBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "0 B";
  const digits = (v: number) => (v < 9.95 ? 1 : 0); // 9.96 reads better as 10 than 10.0
  const shown = (v: number, unit: number) => (unit < 0 ? Math.round(v) : Number(v.toFixed(digits(v))));
  let v = bytes;
  let unit = -1; // bytes
  while (unit < UNITS.length - 1 && shown(v, unit) >= 1024) {
    v /= 1024;
    unit++;
  }
  return unit < 0 ? `${Math.round(v)} B` : `${v.toFixed(digits(v))} ${UNITS[unit]}`;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** A day, in the local time zone: Today, Yesterday, Dec 8, or Dec 8, 2025 in another year. */
export function fmtDay(ms: number | null, nowMs: number): string {
  if (ms === null || !Number.isFinite(ms) || ms <= 0) return "Never";
  const d = new Date(ms);
  const now = new Date(nowMs);
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const days = Math.round((day(now) - day(d)) / 86_400_000);
  if (days === 0) return "Today";
  if (days === 1) return "Yesterday";
  const md = `${MONTHS[d.getMonth()]} ${d.getDate()}`;
  return d.getFullYear() === now.getFullYear() ? md : `${md}, ${d.getFullYear()}`;
}

/** Whether `e` matches a search: every word, in any case, in its title, artist, source or file
 * name. */
export function matches(e: LibraryEntry, query: string): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const hay = [e.title, e.artist ?? "", e.source, e.fileName ?? ""].join("\n").toLowerCase();
  return words.every((w) => hay.includes(w));
}

export type SortKey = "title" | "length" | "size" | "source" | "added" | "played";
export type SortDir = "asc" | "desc";

/** The direction a column starts in: dates and sizes newest and largest first. */
export const FIRST_DIR: Record<SortKey, SortDir> = {
  title: "asc",
  length: "desc",
  size: "desc",
  source: "asc",
  added: "desc",
  played: "desc",
};

const collator = new Intl.Collator(undefined, { sensitivity: "base", numeric: true });

function value(e: LibraryEntry, key: SortKey): number | string | null {
  switch (key) {
    case "title": return e.title;
    case "source": return e.source;
    case "length": return e.durationMs;
    case "size": return e.missing ? null : e.bytes;
    case "added": return e.addedMs;
    case "played": return e.playedMs;
  }
}

/** A sorted copy. Entries with no value (no length, never played, a missing file) go last in
 * either direction, and ties keep the newest first. */
export function sortEntries(entries: LibraryEntry[], key: SortKey, dir: SortDir): LibraryEntry[] {
  const sign = dir === "asc" ? 1 : -1;
  return entries
    .map((e, i) => ({ e, i }))
    .sort((a, b) => {
      const va = value(a.e, key);
      const vb = value(b.e, key);
      if (va === null || vb === null) {
        if (va !== vb) return va === null ? 1 : -1;
      } else {
        const c = typeof va === "string" ? collator.compare(va, vb as string) : va - (vb as number);
        if (c !== 0) return sign * c;
      }
      return a.i - b.i;
    })
    .map((x) => x.e);
}

export type Trim = "oldest" | "largest";

/** When saved downloads take more than `capGb`: the fewest of them, oldest (by last played, else
 * added) or largest first, whose removal brings them under it. Local files never count: removing
 * them frees no space. Empty when nothing is over. */
export function suggestRemoval(view: LibraryView, capGb: number | null, order: Trim): { entries: LibraryEntry[]; freed: number } {
  const none = { entries: [], freed: 0 };
  if (capGb === null) return none;
  const cap = capBytes(capGb);
  if (view.downloadBytes <= cap) return none;
  const candidates = view.entries.filter((e) => e.kind === "download" && !e.missing);
  const used = (e: LibraryEntry) => e.playedMs ?? e.addedMs;
  const ordered = candidates.slice().sort((a, b) => (order === "largest" ? b.bytes - a.bytes : used(a) - used(b)));
  const picked: LibraryEntry[] = [];
  let left = view.downloadBytes;
  for (const e of ordered) {
    if (left <= cap) break;
    picked.push(e);
    left -= e.bytes;
  }
  return { entries: picked, freed: view.downloadBytes - left };
}

/** The panel header's line: how many songs and their total size. */
export function summary(view: LibraryView): string {
  const n = view.entries.length;
  if (!n) return "No songs yet";
  return `${n === 1 ? "1 song" : `${n} songs`} · ${fmtBytes(view.totalBytes)}`;
}

/** What Remove says before it deletes a saved download. A local file is only forgotten. */
export function removeQuestion(e: LibraryEntry): string {
  if (e.missing) return "Remove it from your library? Its file is already gone.";
  return e.kind === "download"
    ? `Delete the saved download (${fmtBytes(e.bytes)})? You would need to download it again.`
    : "Remove it from your library? The file stays on your computer.";
}

/** What a queue row's Keep button is: the song can be kept, is being saved, is in the library, or
 * the last try failed. */
export type Keep = { kind: "keep" } | { kind: "saving" } | { kind: "kept" } | { kind: "failed"; reason: string };

/** The button for a queue entry, or null for none (a song with no link: a local file, or another
 * member's). Kept wins whenever the library holds the link with its file there, however the song
 * got there. Then a save in progress, then the last failure. */
export function keepOf(keepKey: string | null, view: LibraryView, saving: boolean, failed: string | null): Keep | null {
  if (keepKey === null) return null;
  if (view.entries.some((e) => e.linkKey === keepKey && !e.missing)) return { kind: "kept" };
  if (saving) return { kind: "saving" };
  if (failed !== null) return { kind: "failed", reason: failed };
  return { kind: "keep" };
}

/** What the button says to a screen reader, and its tooltip. */
export function keepWords(k: Keep, title: string): { label: string; tip: string } {
  switch (k.kind) {
    case "keep": return { label: `Keep ${title} in your library`, tip: "Keep in your library" };
    case "saving": return { label: `Saving ${title} to your library`, tip: "Saving to your library" };
    case "kept": return { label: `${title} is in your library`, tip: "In your library" };
    case "failed": return { label: `Keep ${title} in your library. The last try failed: ${k.reason}`, tip: "Could not keep it. Press to try again." };
  }
}
