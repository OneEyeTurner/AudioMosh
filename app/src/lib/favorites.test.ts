// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  activeAfterRemoval,
  coverHue,
  favoriteDate,
  favoriteIndex,
  heart,
  isFavorite,
  isRowAct,
  libraryEntryFor,
  librarySong,
  loveKey,
  lovedSong,
  mainAction,
  marks,
  matchesQuery,
  matchingKeys,
  queryWords,
  revealRow,
  searchKey,
  songKey,
  sortFavorites,
  stageSong,
  textKey,
  visibleRange,
} from "./favorites.ts";

const fav = (title, artist, link = null, key = `${title}|${artist}|${link ?? ""}`) => ({
  key,
  title,
  artist,
  link: link === null ? null : { host: "a.test", id: link },
  atMs: 1,
});
const live = (role = "guest") => ({
  key: { member: 1, source: 0 },
  kind: "live",
  role,
  title: "Spotify",
  sourceKind: "apps",
  entry: null,
  durationMs: null,
  can: { skip: false, volume: true },
});
const queued = (role = "guest", title = "audio", entry = 7) => ({
  key: { member: 1, source: 255 },
  kind: "queued",
  role,
  title,
  sourceKind: "file",
  entry,
  durationMs: 1000,
  can: { skip: true, volume: true },
});
const song = (title, artist) => ({ member: 1, source: 0, title, artist, art: null });

test("text folds exactly as Rust folds it", () => {
  const cases = JSON.parse(readFileSync(new URL("./favorites.cases.json", import.meta.url), "utf8"));
  assert.ok(cases.texts.length > 10);
  for (const [text, folded] of cases.texts) assert.equal(textKey(text), folded, JSON.stringify(text));
  assert.notEqual(songKey("a b", "c"), songKey("a", "b c"));
});

test("nothing on stage, or a share that shows no song, has no heart", () => {
  assert.deepEqual(heart(favoriteIndex([]), stageSong(null, undefined, null)), { show: false });
  assert.deepEqual(heart(favoriteIndex([]), stageSong(live(), undefined, null)), { show: false });
  // A peer's queued title of only a zero-width space folds to nothing a favorite can keep.
  assert.deepEqual(heart(favoriteIndex([]), stageSong(queued("guest", "\u200b \u200d", 7), undefined, null)), { show: false });
});

test("a live share's song shows an empty heart, then a full one once it is a favorite", () => {
  const s = stageSong(live(), song("Night Drive", "Mosh Test"), null);
  assert.deepEqual(s, { title: "Night Drive", artist: "Mosh Test", link: null, entry: null });
  const off = heart(favoriteIndex([]), s);
  assert.equal(off.show && off.on, false);
  assert.equal(off.show && off.label, "Favorite Night Drive");
  const on = heart(favoriteIndex([fav("night drive", "MOSH  TEST")]), s);
  assert.equal(on.show && on.on, true);
  assert.equal(on.show && on.label, "Favorite Night Drive", "the label stays; aria-pressed changes");
  assert.equal(heart(favoriteIndex([fav("Night Drive", "Someone else")]), s).on, false);
});

test("a queued track is favorited by its own title, with no artist", () => {
  const s = stageSong(queued(), undefined, "ignored");
  assert.deepEqual(s, { title: "audio", artist: "", link: null, entry: 7 }, "only the owner knows a link");
  assert.equal(isFavorite(favoriteIndex([fav("Audio", "")]), s), true);
  // My own download names its link, so another link with the same title is another song.
  const mine = stageSong(queued("owner"), undefined, "L1");
  assert.equal(isFavorite(favoriteIndex([fav("audio", "", "L2")]), mine), false);
  assert.equal(isFavorite(favoriteIndex([fav("audio", "", "L1")]), mine), true);
  assert.equal(isFavorite(favoriteIndex([fav("audio", "")]), mine), true, "a favorite made without the link");
  // A friend sees my download without its link: either favorite matches.
  assert.equal(isFavorite(favoriteIndex([fav("audio", "", "L2")]), s), true);
});

test("the heart removes every favorite that is the song, and only those", () => {
  const s = stageSong(queued(), undefined, null);
  const list = favoriteIndex([fav("audio", "", "L1", "k1"), fav("other", "", null, "k3"), fav("audio", "", null, "k2")]);
  assert.deepEqual(matchingKeys(list, s), ["k1", "k2"], "in the list's order");
});

test("a Library entry's heart is full for a favorite of the same song and link", () => {
  const entry = (title, artist, linkKey) => ({ title, artist, linkKey });
  const list = favoriteIndex([fav("Night Drive", "Mosh Test", null, "k1"), fav("audio", "", "L1", "k2")]);
  const h = heart(list, librarySong(entry("night drive", "MOSH TEST", null)));
  assert.deepEqual(h, { show: true, on: true, label: "Favorite night drive", tip: "In your favorites. Click to remove it." });
  assert.ok(isFavorite(list, librarySong(entry("audio", null, "L1"))), "no artist reads as empty");
  assert.ok(!isFavorite(list, librarySong(entry("audio", null, "L2"))), "another link");
  assert.deepEqual(matchingKeys(list, librarySong(entry("Night Drive", "Mosh Test", "L9"))), ["k1"]);
});

test("the hearts of a whole library read each favorite once, not once for every row", () => {
  let reads = 0;
  const counted = (f) => Object.defineProperty({ ...f }, "title", { enumerable: true, get: () => (reads++, f.title) });
  const favorites = Array.from({ length: 50 }, (_, i) => counted(fav(`Song ${i}`, "Band", i % 2 ? `L${i}` : null, `k${i}`)));
  const index = favoriteIndex(favorites);
  const rows = Array.from({ length: 400 }, (_, i) => librarySong({ title: `song ${i}`, artist: "BAND", linkKey: i % 4 === 1 ? `L${i}` : null }));
  const on = rows.filter((row) => heart(index, row).on);
  assert.equal(on.length, 50, "every favorite's song is in the library once, and its heart is full");
  // Reading every favorite for every row would be 20,000 reads here.
  assert.ok(reads <= favorites.length + rows.length, `${reads} reads of a favorite's title for ${favorites.length} favorites and ${rows.length} rows`);
});

test("a favorite's date is a day as the Library shows it, or nothing when unknown", () => {
  const now = new Date(2026, 11, 9, 15).getTime();
  assert.equal(favoriteDate(0, now), "");
  assert.equal(favoriteDate(new Date(2026, 11, 9, 1).getTime(), now), "Today");
  assert.equal(favoriteDate(new Date(2026, 11, 8, 23).getTime(), now), "Yesterday");
  assert.equal(favoriteDate(new Date(2026, 11, 2, 12).getTime(), now), "Dec 2");
  assert.equal(favoriteDate(new Date(2025, 11, 8, 12).getTime(), now), "Dec 8, 2025");
});

test("the room hears once per song whether it is a favorite", () => {
  const night = stageSong(live(), song("Night Drive", "Mosh Test"), null);
  assert.equal(loveKey(night, false), "");
  assert.equal(loveKey(null, true), "");
  assert.equal(loveKey(night, true), loveKey(stageSong(live(), song("night drive", "MOSH TEST"), null), true));
  assert.notEqual(loveKey(night, true), loveKey(stageSong(live(), song("Second Wind", "Mosh Test"), null), true));
  // The same title queued twice is two plays.
  assert.notEqual(loveKey(stageSong(queued("guest", "a", 1), undefined, null), true), loveKey(stageSong(queued("guest", "a", 2), undefined, null), true));
});

const cases = JSON.parse(readFileSync(new URL("./favorites.cases.json", import.meta.url), "utf8"));

test("search folds case, accents and the letters NFKD leaves whole", () => {
  for (const [text, key] of cases.folding) assert.equal(searchKey(text).text, key, JSON.stringify(text));
  assert.deepEqual(queryWords("  Señor   SATÉLITE "), ["senor", "satelite"]);
  assert.deepEqual(queryWords("   "), []);
});

test("every word of a query must be in the title or the artist of the same song", () => {
  const list = cases.library.map(([title, artist], i) => fav(title, artist, null, `k${i}`));
  for (const [query, titles] of cases.searches) {
    const found = list.filter((f) => matchesQuery(f, queryWords(query))).map((f) => f.title);
    assert.deepEqual(found, titles, JSON.stringify(query));
  }
  // The words may be split across the title and the artist, but never across two songs.
  const two = [fav("Night Drive", "Mosh Test"), fav("Test Pool", "Night Owl")];
  assert.deepEqual(two.filter((f) => matchesQuery(f, ["drive", "mosh"])).length, 1);
});

test("marks cover the text as written and join back to it", () => {
  for (const [text, query, runs] of cases.marks) {
    const got = marks(text, queryWords(query)).map((s) => (s.mark ? "*" : "") + s.text);
    assert.deepEqual(got, runs, `${JSON.stringify(text)} / ${JSON.stringify(query)}`);
    assert.equal(marks(text, queryWords(query)).map((s) => s.text).join(""), text);
  }
});

test("each sort orders by its field, with no-artist songs last and numbers in order", () => {
  const list = cases.sortList.map(([title, artist, atMs]) => ({ ...fav(title, artist), atMs }));
  const before = list.map((f) => f.title);
  for (const by of Object.keys(cases.sorts)) {
    assert.deepEqual(sortFavorites(list, by).map((f) => f.title), cases.sorts[by], by);
  }
  assert.deepEqual(list.map((f) => f.title), before, "the list is not changed");
});

test("a cover's hue is the same each time, one of 14, and spreads across keys", () => {
  assert.equal(coverHue("night drive\u001fmosh test\u001f"), coverHue("night drive\u001fmosh test\u001f"));
  // FNV-1a 32 of "a" is 0xe40c292c, which is 12 modulo 14, and the 13th hue is 322.
  assert.equal(coverHue("a"), 322);
  const seen = new Set(Array.from({ length: 400 }, (_, i) => coverHue(`song ${i}`)));
  assert.equal(seen.size, 14);
});

const entry = (title, artist, linkKey = null, missing = false, id = 1) => ({
  id,
  title,
  artist,
  durationMs: 1000,
  bytes: 1,
  addedMs: 1,
  playedMs: null,
  kind: linkKey ? "download" : "local",
  source: linkKey ? "a.test" : "File",
  fileName: null,
  missing,
  linkKey,
});

test("a library file is the same song when title and artist fold alike, it is there, and the links agree", () => {
  const f = fav("Night Drive", "Mosh Test");
  assert.equal(libraryEntryFor(f, [entry("night  DRIVE", "mosh test")])?.id, 1);
  assert.equal(libraryEntryFor(f, [entry("Night Drive", null)]), null, "another artist");
  assert.equal(libraryEntryFor(f, [entry("Night Drive", "Mosh Test", null, true)]), null, "the file is gone");
  const linked = fav("audio", "", "L1");
  assert.equal(libraryEntryFor(linked, [entry("audio", null, "L2")]), null, "two different links");
  assert.equal(libraryEntryFor(linked, [entry("audio", null, null)])?.id, 1, "a file with no link");
  assert.equal(libraryEntryFor(linked, [entry("audio", null, "L2", false, 1), entry("audio", null, "L1", false, 2)])?.id, 2, "the same link wins");
});

test("Enter queues a link, else a library file, else copies; the lobby only copies", () => {
  const withLink = fav("audio", "", "L1");
  const bare = fav("Night Drive", "Mosh Test");
  const inLibrary = entry("Night Drive", "Mosh Test");
  assert.deepEqual(mainAction(withLink, [], true), { kind: "queueLink" });
  assert.deepEqual(mainAction(bare, [inLibrary], true), { kind: "queueLibrary", entry: inLibrary });
  assert.deepEqual(mainAction(bare, [], true), { kind: "copy" }, "a friend's live share has neither");
  assert.deepEqual(mainAction(withLink, [inLibrary], false), { kind: "copy" });
  assert.deepEqual(mainAction(bare, [inLibrary], false), { kind: "copy" });
});

test("only the rows in view and a few more either side are drawn", () => {
  // 500 rows of 56 px in a 560 px list: ten rows fit.
  assert.deepEqual(visibleRange(0, 560, 56, 500, 6), { start: 0, end: 16, before: 0, after: 484 * 56 });
  assert.deepEqual(visibleRange(14000, 560, 56, 500, 6), { start: 244, end: 266, before: 244 * 56, after: 234 * 56 });
  const end = visibleRange(500 * 56 - 560, 560, 56, 500, 6);
  assert.deepEqual([end.start, end.end, end.after], [484, 500, 0]);
  // A row cut off by the scroll still counts.
  assert.deepEqual(visibleRange(30, 560, 56, 500, 0), { start: 0, end: 11, before: 0, after: 489 * 56 });
  assert.deepEqual(visibleRange(0, 560, 56, 0, 6), { start: 0, end: 0, before: 0, after: 0 });
  assert.deepEqual(visibleRange(0, 560, 56, 3, 6), { start: 0, end: 3, before: 0, after: 0 });
  assert.deepEqual(visibleRange(99999, 560, 56, 3, 6), { start: 3, end: 3, before: 168, after: 0 }, "scrolled past a list that shrank");
});

test("after a removal the highlight stays, else moves to the next song, else the one before", () => {
  const shown = ["a", "b", "c", "d"].map((key) => ({ key }));
  assert.equal(activeAfterRemoval(shown, 1, new Set(["c"])), "b", "the highlighted song stays");
  assert.equal(activeAfterRemoval(shown, 1, new Set(["b", "c"])), "d");
  assert.equal(activeAfterRemoval(shown, 2, new Set(["c", "d"])), "b", "nothing after it stays");
  assert.equal(activeAfterRemoval(shown, 3, new Set(["a", "b", "c", "d"])), null);
  assert.equal(activeAfterRemoval([], -1, new Set()), null);
});

test("only the four row actions run from a click", () => {
  for (const act of ["queue", "copy", "open", "remove"]) assert.ok(isRowAct(act), act);
  for (const act of ["check", "", undefined, "Remove"]) assert.ok(!isRowAct(act), String(act));
});

test("a row is revealed with the least scroll", () => {
  assert.equal(revealRow(5, 0, 560, 56), 0, "already in view");
  assert.equal(revealRow(12, 0, 560, 56), 13 * 56 - 560);
  assert.equal(revealRow(2, 560, 560, 56), 112);
});

test("the loved song is the first seat's song that is a favorite, else none", () => {
  const a = { title: "Night Drive", artist: "MOSH Test", link: null, entry: null };
  const b = { title: "Other", artist: "Band", link: null, entry: null };
  const list = favoriteIndex([fav("night drive", "MOSH  TEST"), fav("other", "band")]);
  assert.equal(lovedSong(list, [b, a]), b);
  assert.equal(lovedSong(list, [null, a, b]), a);
  assert.equal(lovedSong(favoriteIndex([fav("night drive", "MOSH  TEST")]), [b, a]), a);
  assert.equal(lovedSong(list, [{ ...a, title: "Unsaved" }, null]), null);
  assert.equal(lovedSong(list, []), null);
  assert.equal(lovedSong(favoriteIndex([]), [a]), null);
});
