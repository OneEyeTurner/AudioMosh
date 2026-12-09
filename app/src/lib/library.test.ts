import { test } from "node:test";
import assert from "node:assert/strict";
import { EMPTY_LIBRARY, keepOf, keepWords, capBytes, fmtBytes, fmtDay, matches, removeQuestion, replaces, sortEntries, suggestRemoval, summary, type LibraryEntry, type LibraryView } from "./library.ts";

const MB = 1024 * 1024;

function entry(id: number, over: Partial<LibraryEntry> = {}): LibraryEntry {
  return {
    id,
    title: `Song ${id}`,
    artist: null,
    durationMs: 1000 * id,
    bytes: id * MB,
    addedMs: id * 1000,
    playedMs: null,
    kind: "download",
    source: "YouTube",
    fileName: null,
    missing: false,
    linkKey: null,
    ...over,
  };
}

function view(entries: LibraryEntry[]): LibraryView {
  const there = entries.filter((e) => !e.missing);
  return {
    ...EMPTY_LIBRARY,
    entries,
    totalBytes: there.reduce((a, e) => a + e.bytes, 0),
    downloadBytes: there.filter((e) => e.kind === "download").reduce((a, e) => a + e.bytes, 0),
  };
}

test("sizes read in human units of 1024", () => {
  assert.equal(fmtBytes(0), "0 B");
  assert.equal(fmtBytes(1023), "1023 B");
  assert.equal(fmtBytes(1024), "1.0 KB");
  assert.equal(fmtBytes(1536), "1.5 KB");
  assert.equal(fmtBytes(9.4 * MB), "9.4 MB");
  assert.equal(fmtBytes(9.96 * MB), "10 MB");
  assert.equal(fmtBytes(250 * MB), "250 MB");
  assert.equal(fmtBytes(1024 * MB), "1.0 GB");
  assert.equal(fmtBytes(2.25 * 1024 * MB), "2.3 GB");
  assert.equal(fmtBytes(12 * 1024 * MB), "12 GB");
  // Just under a unit never reads as 1024 of the smaller one.
  assert.equal(fmtBytes(1023.7), "1.0 KB");
  assert.equal(fmtBytes(MB - 1), "1.0 MB");
  assert.equal(fmtBytes(1023.7 * MB), "1.0 GB");
  assert.equal(fmtBytes(1024 * 1024 * MB - 1), "1.0 TB");
  assert.equal(fmtBytes(1023.4 * MB), "1023 MB");
  for (const odd of [-5, NaN, Infinity]) assert.equal(fmtBytes(odd), "0 B", String(odd));
});

test("days read as today, yesterday, a date, or a date in another year", () => {
  const now = new Date(2026, 11, 8, 15, 0).getTime();
  assert.equal(fmtDay(new Date(2026, 11, 8, 0, 5).getTime(), now), "Today");
  assert.equal(fmtDay(new Date(2026, 11, 7, 23, 59).getTime(), now), "Yesterday");
  assert.equal(fmtDay(new Date(2026, 2, 1).getTime(), now), "Mar 1");
  assert.equal(fmtDay(new Date(2025, 11, 31).getTime(), now), "Dec 31, 2025");
  assert.equal(fmtDay(null, now), "Never");
  assert.equal(fmtDay(0, now), "Never");
});

test("a search matches every word in the title, artist, source or file name", () => {
  const e = entry(1, { title: "Night Drive", artist: "Mosh Test", source: "example.com", fileName: null });
  for (const q of ["", "  ", "night", "DRIVE night", "mosh", "example", "drive test"]) assert.ok(matches(e, q), q);
  for (const q of ["day", "night day", "youtube"]) assert.ok(!matches(e, q), q);
  assert.ok(matches(entry(2, { kind: "local", source: "File", fileName: "mix-07.flac" }), "mix-07"));
});

test("sorting by size, date and title keeps entries without a value last", () => {
  const a = entry(1, { title: "beta", bytes: 5 * MB, playedMs: 50 });
  const b = entry(2, { title: "Alpha", bytes: 9 * MB, durationMs: null });
  const c = entry(3, { title: "song 10", bytes: 1 * MB, missing: true, playedMs: 70 });
  const d = entry(4, { title: "song 9", bytes: 1 * MB });
  const ids = (xs: LibraryEntry[]) => xs.map((e) => e.id);
  const all = [d, c, b, a];
  assert.deepEqual(ids(sortEntries(all, "size", "desc")), [2, 1, 4, 3], "a missing file has no size");
  assert.deepEqual(ids(sortEntries(all, "size", "asc")), [4, 1, 2, 3]);
  assert.deepEqual(ids(sortEntries(all, "title", "asc")), [2, 1, 4, 3], "numbers in titles sort as numbers");
  assert.deepEqual(ids(sortEntries(all, "added", "desc")), [4, 3, 2, 1]);
  assert.deepEqual(ids(sortEntries(all, "played", "desc")), [3, 1, 4, 2], "never played goes last, newest first");
  assert.deepEqual(ids(sortEntries(all, "length", "asc")), [1, 3, 4, 2]);
  assert.deepEqual(ids(all), [4, 3, 2, 1], "a copy");
});

test("totals and the header line", () => {
  assert.equal(summary(view([])), "No songs yet");
  assert.equal(summary(view([entry(1)])), "1 song · 1.0 MB");
  assert.equal(summary(view([entry(1), entry(2, { kind: "local", source: "File" })])), "2 songs · 3.0 MB");
});

test("past the limit, the fewest oldest or largest saved downloads bring it under", () => {
  const big = 700 * MB;
  const v = view([
    entry(1, { bytes: big, addedMs: 100, playedMs: 900 }),
    entry(2, { bytes: 200 * MB, addedMs: 200 }),
    entry(3, { bytes: big, addedMs: 300 }),
    entry(4, { bytes: 5 * 1024 * MB, kind: "local", source: "File" }),
    entry(5, { bytes: 900 * MB, addedMs: 50, missing: true }),
  ]);
  assert.equal(v.downloadBytes, 1600 * MB);
  // 1600 MB of saved downloads against 1 GB: 576 MB too many. Local and missing files never count.
  const oldest = suggestRemoval(v, 1, "oldest");
  assert.deepEqual(oldest.entries.map((e) => e.id), [2, 3], "by last played, else added");
  assert.equal(oldest.freed, 900 * MB);
  const largest = suggestRemoval(v, 1, "largest");
  assert.deepEqual(largest.entries.map((e) => e.id), [1]);
  assert.equal(largest.freed, big);
  assert.ok(v.downloadBytes - largest.freed <= capBytes(1));
  // Under the limit, or no limit: nothing to suggest.
  assert.deepEqual(suggestRemoval(v, 2, "oldest").entries, []);
  assert.deepEqual(suggestRemoval(v, null, "largest").entries, []);
});

test("removing a download asks about its file, a local file stays", () => {
  assert.match(removeQuestion(entry(1, { bytes: 3 * MB })), /Delete the saved download \(3\.0 MB\)/);
  assert.match(removeQuestion(entry(1, { kind: "local" })), /stays on your computer/);
  assert.match(removeQuestion(entry(1, { missing: true })), /already gone/);
});

test("an older list never replaces a newer one, whatever order answers arrive in", () => {
  const at = (generation: number, ids: number[]): LibraryView => ({ ...EMPTY_LIBRARY, generation, entries: ids.map((id) => entry(id)) });
  assert.ok(replaces(null, at(0, [1, 2])), "the first list");
  // A list taken before a removal answers after the removal's own list.
  const removed = at(4, [1]);
  assert.ok(!replaces(removed, at(3, [1, 2])), "the removed row stays gone");
  assert.ok(replaces(removed, at(4, [1])), "the same changes, sizes read again");
  assert.ok(replaces(removed, at(5, [1, 3])));
});

test("keepOf shows no button without a link key", () => {
  assert.equal(keepOf(null, view([entry(1, { linkKey: "k" })]), false, null), null);
});

test("keepOf is keep until the library holds the link with its file", () => {
  assert.deepEqual(keepOf("k", view([]), false, null), { kind: "keep" });
  assert.deepEqual(keepOf("k", view([entry(1, { linkKey: "other" }), entry(2)]), false, null), { kind: "keep" });
  assert.deepEqual(keepOf("k", view([entry(1, { linkKey: "k", missing: true })]), false, null), { kind: "keep" });
  assert.deepEqual(keepOf("k", view([entry(1, { linkKey: "k" })]), false, null), { kind: "kept" });
});

test("keepOf ranks kept, then saving, then the last failure", () => {
  const held = view([entry(1, { linkKey: "k" })]);
  assert.deepEqual(keepOf("k", held, true, "no room"), { kind: "kept" });
  assert.deepEqual(keepOf("k", view([]), true, "no room"), { kind: "saving" });
  assert.deepEqual(keepOf("k", view([]), false, "no room"), { kind: "failed", reason: "no room" });
});

test("keepWords names the song and the state", () => {
  assert.deepEqual(keepWords({ kind: "keep" }, "A"), { label: "Keep A in your library", tip: "Keep in your library" });
  assert.deepEqual(keepWords({ kind: "saving" }, "A"), { label: "Saving A to your library", tip: "Saving to your library" });
  assert.deepEqual(keepWords({ kind: "kept" }, "A"), { label: "A is in your library", tip: "In your library" });
  assert.deepEqual(keepWords({ kind: "failed", reason: "full" }, "A"), {
    label: "Keep A in your library. The last try failed: full",
    tip: "Could not keep it. Press to try again.",
  });
});
