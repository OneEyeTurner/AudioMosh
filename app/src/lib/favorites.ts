import type { NowPlayingView, SongView } from "./api";
import { fmtDay, type LibraryEntry } from "./library.ts";

/** A favorite as Rust keeps it in `favorites.json`. The link a download came from stays in Rust:
 * the page sees its host, and an id that is the same only for the same link. */
export interface FavoriteView {
  /** Names the favorite to `removeFavorites`. */
  key: string;
  title: string;
  artist: string;
  link: { host: string; id: string } | null;
  /** When it was favorited, in ms since the Unix epoch. 0 when the file did not say. */
  atMs: number;
}

/** The song on the stage, as the heart compares it. Peer text: draw it isolated. */
export interface StageSong {
  title: string;
  artist: string;
  /** The link id of my own queued download, which only this machine knows. */
  link: string | null;
  /** The queue entry, for a queued track. Rust looks its link up by it. */
  entry: number | null;
}

/** What a heart compares: a stage song's, or a Library entry's by `librarySong`. */
export type HeartSong = Pick<StageSong, "title" | "artist" | "link">;

/** Unicode's Default_Ignorable_Code_Point, as `mosh_core::wire` lists it. */
const IGNORABLE =
  /[\u00AD\u034F\u061C\u115F\u1160\u17B4\u17B5\u180B-\u180F\u200B-\u200F\u202A-\u202E\u2060-\u206F\u3164\uFE00-\uFE0F\uFEFF\uFFA0\uFFF0-\uFFF8\u{1BCA0}-\u{1BCA3}\u{1D173}-\u{1D17A}\u{E0000}-\u{E0FFF}]/gu;
/** Unicode's White_Space, which Rust's `split_whitespace` splits on. JavaScript's `\s` differs. */
const SPACE = /[\t\n\v\f\r \u0085\u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]+/u;

/** Text as it compares: `mosh_core::wire::text_key`, character for character. Lowercasing goes
 * one character at a time, as Rust's does, so a final sigma folds the same. `favorites.cases.json`
 * holds the cases both must agree on. */
export function textKey(s: string): string {
  const kept = Array.from(s.replace(IGNORABLE, ""), (c) => c.toLowerCase()).join("");
  return kept.split(SPACE).filter(Boolean).join(" ");
}

/** Title and artist as one key, as `favorites::song_key` makes it. */
export const songKey = (title: string, artist: string) => `${textKey(title)}\u001f${textKey(artist)}`;

/** The favorites under each song key. The Library draws a heart on every row, so a heart looks
 * its song up here and never reads the whole list. Build it once for each list. */
export type FavoriteIndex = ReadonlyMap<string, readonly FavoriteView[]>;

export function favoriteIndex(list: readonly FavoriteView[]): FavoriteIndex {
  const index = new Map<string, FavoriteView[]>();
  for (const f of list) {
    const key = songKey(f.title, f.artist);
    const same = index.get(key);
    if (same) same.push(f);
    else index.set(key, [f]);
  }
  return index;
}

/** Every favorite that is song `s`, in the list's order: the same title and artist, and not two
 * different links. A friend's queued download has no link here, so it matches a favorite made from
 * the link. */
function favoritesOf(index: FavoriteIndex, s: HeartSong): readonly FavoriteView[] {
  const same = index.get(songKey(s.title, s.artist)) ?? [];
  return s.link === null ? same : same.filter((f) => f.link === null || f.link.id === s.link);
}

export const isFavorite = (index: FavoriteIndex, s: HeartSong | null) => s !== null && favoritesOf(index, s).length > 0;

/** The keys of every favorite that is `s`, which the heart removes together. */
export const matchingKeys = (index: FavoriteIndex, s: HeartSong) => favoritesOf(index, s).map((f) => f.key);

export const librarySong = (e: LibraryEntry): HeartSong => ({ title: e.title, artist: e.artist ?? "", link: e.linkKey });

/** The song the stage card shows: a live share's song when its owner shows one, else a queued
 * track's own title. A share that shows no song has nothing to favorite. */
export function stageSong(np: NowPlayingView | null | undefined, song: SongView | undefined, stageLink: string | null): StageSong | null {
  if (!np) return null;
  const s: StageSong | null =
    np.kind === "live"
      ? song ? { title: song.title, artist: song.artist, link: null, entry: null } : null
      : { title: np.title, artist: "", link: np.role === "owner" ? stageLink : null, entry: np.entry };
  // A title that folds to nothing is not one a favorite can keep, so it has no heart.
  return s && textKey(s.title) !== "" ? s : null;
}

export type Heart = { show: false } | { show: true; on: boolean; label: string; tip: string };

/** A seat's heart, or a Library entry's. Its label stays the same pressed or not: `aria-pressed`
 * says which. */
export function heart(index: FavoriteIndex, s: HeartSong | null): Heart {
  if (!s) return { show: false };
  const on = isFavorite(index, s);
  return { show: true, on, label: `Favorite ${s.title}`, tip: on ? "In your favorites. Click to remove it." : "Add to your favorites" };
}

/** The song the room hears me love: the first seat's song that is one of my favorites, or null.
 * `songs` holds each seat's song in seat order, null for a seat that shows none. */
export function lovedSong(index: FavoriteIndex, songs: readonly (StageSong | null)[]): StageSong | null {
  return songs.find((s) => isFavorite(index, s)) ?? null;
}

/** What the room was last told about the stage song, so the same answer goes out once. */
export const loveKey = (s: StageSong | null, on: boolean) =>
  on && s ? `${songKey(s.title, s.artist)}\u001f${s.entry ?? ""}` : "";

/** The day a favorite was made, as the Library dates its songs: Today, Yesterday or the day.
 * Empty when the file did not say. */
export const favoriteDate = (atMs: number, nowMs: number) => (atMs > 0 ? fmtDay(atMs, nowMs) : "");

/** Text as the search compares it, and for each folded character where it came from in the
 * original. `from[i]` and `to[i]` bound the UTF-16 range that folded character `i` came from. */
export interface SearchKey {
  text: string;
  from: number[];
  to: number[];
}

/** Letters NFKD leaves whole. The search folds them by hand. */
const SPECIAL: Record<string, string> = {
  "ß": "ss", "ẞ": "ss", "æ": "ae", "Æ": "ae", "œ": "oe", "Œ": "oe", "ø": "o", "Ø": "o",
  "ł": "l", "Ł": "l", "đ": "d", "Đ": "d", "ð": "d", "Ð": "d", "þ": "th", "Þ": "th", "ı": "i",
};
const IGNORABLE_CHAR = new RegExp(IGNORABLE.source, "u");
const SPACE_CHAR = new RegExp(`^${SPACE.source}$`, "u");
const MARKS = /\p{M}/gu;

/** `s` folded the way `textKey` folds it, then without accents: the marks NFKD splits off are
 * dropped, and ß, æ, œ, ø, ł, đ, ð, þ and ı fold by hand. "Señor" and "senor" share a key, and
 * so do "Cœur" and "coeur". The map lets a match be marked on the text as written. */
export function searchKey(s: string): SearchKey {
  let text = "";
  const from: number[] = [];
  const to: number[] = [];
  let at = 0;
  for (const ch of s) {
    const start = at;
    at += ch.length;
    if (IGNORABLE_CHAR.test(ch)) continue;
    const folded = SPACE_CHAR.test(ch) ? " " : (SPECIAL[ch] ?? ch.normalize("NFKD").replace(MARKS, "").toLowerCase());
    const joinsPrevious = folded === "";
    if (joinsPrevious && to.length) to[to.length - 1] = at;
    for (const c of folded) {
      if (c === " " && (text === "" || text.endsWith(" "))) continue;
      text += c;
      for (let unit = 0; unit < c.length; unit++) {
        from.push(start);
        to.push(at);
      }
    }
  }
  if (text.endsWith(" ")) {
    text = text.slice(0, -1);
    from.pop();
    to.pop();
  }
  return { text, from, to };
}

/** The words of a query, folded. Empty for a query of only spaces. */
export const queryWords = (q: string): string[] => searchKey(q).text.split(" ").filter(Boolean);

const keys = new WeakMap<FavoriteView, { title: SearchKey; artist: SearchKey }>();
function keysOf(f: FavoriteView) {
  let k = keys.get(f);
  if (!k) keys.set(f, (k = { title: searchKey(f.title), artist: searchKey(f.artist) }));
  return k;
}

/** Whether every word is in the title or the artist of the same song. No words match all. */
export function matchesQuery(f: FavoriteView, words: string[]): boolean {
  if (!words.length) return true;
  const { title, artist } = keysOf(f);
  return words.every((w) => title.text.includes(w) || artist.text.includes(w));
}

/** A run of `marks` output: `mark` is set where a query word matched. */
export interface Segment {
  text: string;
  mark: boolean;
}

/** `text` in runs, with every match of a word marked. The runs cover `text` as written, with its
 * accents and case, and join back to it. */
export function marks(text: string, words: string[]): Segment[] {
  if (!words.length) return [{ text, mark: false }];
  const k = searchKey(text);
  const spans: [number, number][] = [];
  for (const w of words) {
    for (let i = k.text.indexOf(w); i >= 0; i = k.text.indexOf(w, i + 1)) spans.push([k.from[i], k.to[i + w.length - 1]]);
  }
  const out: Segment[] = [];
  let at = 0;
  for (const [a, b] of mergeSpans(spans)) {
    if (a > at) out.push({ text: text.slice(at, a), mark: false });
    out.push({ text: text.slice(a, b), mark: true });
    at = b;
  }
  if (at < text.length) out.push({ text: text.slice(at), mark: false });
  return out.length ? out : [{ text, mark: false }];
}

function mergeSpans(spans: [number, number][]): [number, number][] {
  const merged: [number, number][] = [];
  for (const [a, b] of [...spans].sort((x, y) => x[0] - y[0] || x[1] - y[1])) {
    const last = merged[merged.length - 1];
    if (last && a <= last[1]) last[1] = Math.max(last[1], b);
    else merged.push([a, b]);
  }
  return merged;
}

export type FavoriteSort = "newest" | "title" | "artist";

const collator = new Intl.Collator(undefined, { sensitivity: "base", numeric: true });

const noArtistLast = (a: FavoriteView, b: FavoriteView) => Number(a.artist.trim() === "") - Number(b.artist.trim() === "");

const SORTS: Record<FavoriteSort, (a: FavoriteView, b: FavoriteView) => number> = {
  newest: (a, b) => b.atMs - a.atMs || collator.compare(a.title, b.title),
  title: (a, b) => collator.compare(a.title, b.title) || b.atMs - a.atMs,
  artist: (a, b) => noArtistLast(a, b) || collator.compare(a.artist, b.artist) || collator.compare(a.title, b.title) || b.atMs - a.atMs,
};

/** `list` in the order `by` names. Title and artist ignore case and accents and read numbers as
 * numbers, so "Track 2" comes before "Track 10". */
export const sortFavorites = (list: readonly FavoriteView[], by: FavoriteSort): FavoriteView[] => [...list].sort(SORTS[by]);

const HUES = [0, 16, 30, 150, 172, 188, 204, 222, 245, 262, 280, 300, 322, 340] as const;

/** The same favorite has the same hue everywhere: FNV-1a 32 of its key picks one of 14. */
export function coverHue(key: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < key.length; i++) {
    h ^= key.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return HUES[h % HUES.length];
}

const songKeys = new WeakMap<object, string>();
function songKeyOf(o: { title: string; artist: string | null }): string {
  let k = songKeys.get(o);
  if (k === undefined) songKeys.set(o, (k = songKey(o.title, o.artist ?? "")));
  return k;
}

/** The library file that is the same song as `f`, or null. The file must be there, and a favorite
 * and a download that both name a link must name the same one. A download with the favorite's own
 * link wins over one with none. */
export function libraryEntryFor(f: FavoriteView, entries: readonly LibraryEntry[]): LibraryEntry | null {
  const want = songKeyOf(f);
  let found: LibraryEntry | null = null;
  for (const e of entries) {
    if (e.missing || songKeyOf(e) !== want) continue;
    if (f.link && e.linkKey) {
      if (f.link.id === e.linkKey) return e;
    } else found ??= e;
  }
  return found;
}

/** What Enter does with a favorite: queue its link, queue the library file that is the same song,
 * or copy its name. Copy is also what a friend's live share and the lobby get. */
const ROW_ACTS = ["queue", "copy", "open", "remove"] as const;
/** What a row's buttons and the selection bar do. */
export type RowAct = (typeof ROW_ACTS)[number];
export const isRowAct = (s: string | undefined): s is RowAct => (ROW_ACTS as readonly (string | undefined)[]).includes(s);

/** The key the highlight moves to when the songs in `gone` leave `shown`: the highlighted song if
 * it stays, else the next one that stays, else the nearest one before it. */
export function activeAfterRemoval(shown: readonly { key: string }[], activeAt: number, gone: ReadonlySet<string>): string | null {
  const from = Math.max(0, activeAt);
  const stays = (f: { key: string }) => !gone.has(f.key);
  return (shown.slice(from).find(stays) ?? shown.slice(0, from).reverse().find(stays))?.key ?? null;
}

export type FavoriteAction = { kind: "queueLink" } | { kind: "queueLibrary"; entry: LibraryEntry } | { kind: "copy" };

export function mainAction(f: FavoriteView, entries: readonly LibraryEntry[], inRoom: boolean): FavoriteAction {
  if (!inRoom) return { kind: "copy" };
  if (f.link) return { kind: "queueLink" };
  const entry = libraryEntryFor(f, entries);
  return entry ? { kind: "queueLibrary", entry } : { kind: "copy" };
}

/** The rows to draw in a list of fixed-height rows: `start` up to but not `end`, with `overscan`
 * more on each side. `before` and `after` are the heights the spacers keep for the rest. */
export function visibleRange(scrollTop: number, viewportHeight: number, rowHeight: number, count: number, overscan: number) {
  const first = Math.floor(Math.max(0, scrollTop) / rowHeight);
  const last = Math.ceil((Math.max(0, scrollTop) + Math.max(0, viewportHeight)) / rowHeight);
  const start = Math.min(count, Math.max(0, first - overscan));
  const end = Math.min(count, Math.max(start, last + overscan));
  return { start, end, before: start * rowHeight, after: (count - end) * rowHeight };
}

/** The scroll position that brings row `index` fully into view, or `scrollTop` when it is. */
export function revealRow(index: number, scrollTop: number, viewportHeight: number, rowHeight: number): number {
  const top = index * rowHeight;
  if (top < scrollTop) return top;
  const bottom = top + rowHeight;
  return bottom > scrollTop + viewportHeight ? bottom - viewportHeight : scrollTop;
}
