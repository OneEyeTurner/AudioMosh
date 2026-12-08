// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { favoriteDate, heart, isFavorite, loveKey, matchingKeys, songKey, stageSong, textKey } from "./favorites.ts";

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
  assert.deepEqual(heart([], stageSong(null, undefined, null)), { show: false });
  assert.deepEqual(heart([], stageSong(live(), undefined, null)), { show: false });
  // A peer's queued title of only a zero-width space folds to nothing a favorite can keep.
  assert.deepEqual(heart([], stageSong(queued("guest", "\u200b \u200d", 7), undefined, null)), { show: false });
});

test("a live share's song shows an empty heart, then a full one once it is a favorite", () => {
  const s = stageSong(live(), song("Night Drive", "Mosh Test"), null);
  assert.deepEqual(s, { title: "Night Drive", artist: "Mosh Test", link: null, entry: null });
  const off = heart([], s);
  assert.equal(off.show && off.on, false);
  assert.equal(off.show && off.label, "Favorite Night Drive");
  const on = heart([fav("night drive", "MOSH  TEST")], s);
  assert.equal(on.show && on.on, true);
  assert.equal(on.show && on.label, "Favorite Night Drive", "the label stays; aria-pressed changes");
  assert.equal(heart([fav("Night Drive", "Someone else")], s).on, false);
});

test("a queued track is favorited by its own title, with no artist", () => {
  const s = stageSong(queued(), undefined, "ignored");
  assert.deepEqual(s, { title: "audio", artist: "", link: null, entry: 7 }, "only the owner knows a link");
  assert.equal(isFavorite([fav("Audio", "")], s), true);
  // My own download names its link, so another link with the same title is another song.
  const mine = stageSong(queued("owner"), undefined, "L1");
  assert.equal(isFavorite([fav("audio", "", "L2")], mine), false);
  assert.equal(isFavorite([fav("audio", "", "L1")], mine), true);
  assert.equal(isFavorite([fav("audio", "")], mine), true, "a favorite made without the link");
  // A friend sees my download without its link: either favorite matches.
  assert.equal(isFavorite([fav("audio", "", "L2")], s), true);
});

test("the heart removes every favorite that is the song, and only those", () => {
  const s = stageSong(queued(), undefined, null);
  const list = [fav("audio", "", "L1", "k1"), fav("audio", "", null, "k2"), fav("other", "", null, "k3")];
  assert.deepEqual(matchingKeys(list, s), ["k1", "k2"]);
});

test("a favorite's date is a day, or nothing when unknown", () => {
  assert.equal(favoriteDate(0), "");
  assert.equal(favoriteDate(Date.UTC(2026, 11, 8, 12), "en-US"), "Dec 8, 2026");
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
