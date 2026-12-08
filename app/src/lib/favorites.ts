import type { NowPlayingView, SongView } from "./api";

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

/** Whether favorite `f` is song `s`: the same title and artist, and not two different links. A
 * friend's queued download has no link here, so it matches a favorite made from the link. */
export function matches(f: FavoriteView, s: StageSong): boolean {
  return songKey(f.title, f.artist) === songKey(s.title, s.artist) && (f.link === null || s.link === null || f.link.id === s.link);
}

export const isFavorite = (list: FavoriteView[], s: StageSong | null) => s !== null && list.some((f) => matches(f, s));

/** The keys of every favorite that is `s`, which the heart removes together. */
export const matchingKeys = (list: FavoriteView[], s: StageSong) => list.filter((f) => matches(f, s)).map((f) => f.key);

/** The song the stage card shows: a live share's song when its owner shows one, else a queued
 * track's own title. A share that shows no song has nothing to favorite. This is also the hook
 * for the personal library: an entry is a favorite when `isFavorite` holds for its title, artist
 * and link id. */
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

/** The stage card's heart. Its label stays the same pressed or not: `aria-pressed` says which. */
export function heart(list: FavoriteView[], s: StageSong | null): Heart {
  if (!s) return { show: false };
  const on = isFavorite(list, s);
  return { show: true, on, label: `Favorite ${s.title}`, tip: on ? "In your favorites. Click to remove it." : "Add to your favorites" };
}

/** What the room was last told about the stage song, so the same answer goes out once. */
export const loveKey = (s: StageSong | null, on: boolean) =>
  on && s ? `${songKey(s.title, s.artist)}\u001f${s.entry ?? ""}` : "";

/** The day a favorite was made, in the user's locale. Empty when the file did not say. */
export const favoriteDate = (atMs: number, locale?: string) =>
  atMs > 0 ? new Date(atMs).toLocaleDateString(locale, { year: "numeric", month: "short", day: "numeric" }) : "";
