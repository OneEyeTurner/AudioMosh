// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test, mock, afterEach } from "node:test";
import assert from "node:assert/strict";
import { announce, inputKind, lengthText, MIN_AUTO_CHARS, PAUSE_MS, Searcher, typedByHand } from "./search.ts";

afterEach(() => mock.timers.reset());

const hit = (id, over = {}) => ({ id, url: `https://www.youtube.com/watch?v=${id}`, title: `Title ${id}`, channel: "Chan", lengthMs: 214000, live: false, ...over });
const flush = () => new Promise((r) => setImmediate(r));

function rig() {
  mock.timers.enable({ apis: ["setTimeout"] });
  const searches = [];
  const thumbs = new Map();
  const log = { cancels: 0, states: [] };
  const searcher = new Searcher({
    search: (words) => new Promise((resolve, reject) => searches.push({ words, resolve, reject })),
    cancel: () => void log.cancels++,
    thumbnail: (id) => new Promise((resolve) => thumbs.set(id, resolve)),
    set: (s) => log.states.push(s),
  });
  return { searcher, searches, thumbs, log };
}

test("a link is text with a scheme, anything else is words", () => {
  assert.equal(inputKind(""), "empty");
  assert.equal(inputKind("   "), "empty");
  assert.equal(inputKind("https://youtu.be/dQw4w9WgXcQ"), "link");
  assert.equal(inputKind("  file:///home/me/a.mp3"), "link");
  assert.equal(inputKind("HTTP://x"), "link");
  assert.equal(inputKind("never gonna give you up"), "words");
  assert.equal(inputKind("youtube.com/watch?v=abc"), "words");
  assert.equal(inputKind("C:\\music\\a.mp3"), "words");
  assert.equal(inputKind("see https://x.y"), "words");
});

test("the length reads as minutes, hours, Live, or nothing", () => {
  assert.equal(lengthText({ lengthMs: 214000, live: false }), "3:34");
  assert.equal(lengthText({ lengthMs: 3723000, live: false }), "1:02:03");
  assert.equal(lengthText({ lengthMs: 5999, live: false }), "0:05");
  assert.equal(lengthText({ lengthMs: 60000, live: false }), "1:00");
  assert.equal(lengthText({ lengthMs: null, live: false }), "");
  assert.equal(lengthText({ lengthMs: null, live: true }), "Live");
  assert.equal(lengthText({ lengthMs: 1000, live: true }), "Live");
});

test("the screen reader hears how many results came back", () => {
  const results = (n) => ({ phase: "results", words: "x", hits: Array.from({ length: n }, (_, i) => ({ ...hit(`id${i}`), thumb: null })), active: null, open: true });
  assert.equal(announce({ phase: "idle" }), "");
  assert.equal(announce({ phase: "waiting", words: "x" }), "");
  assert.equal(announce({ phase: "searching", words: "x" }), "Searching YouTube");
  assert.equal(announce(results(3)), "3 results. Use the up and down arrow keys to choose one.");
  assert.equal(announce(results(1)), "1 result. Use the up and down arrow keys to choose one.");
  assert.equal(announce(results(0)), "No results.");
  assert.equal(announce({ phase: "failed", words: "x", message: "no" }), "");
});

test("no search before the pause, one after it", async () => {
  const { searcher, searches } = rig();
  searcher.typed("lofi beats", true);
  assert.equal(searcher.state.phase, "waiting");
  mock.timers.tick(PAUSE_MS - 1);
  assert.equal(searches.length, 0);
  mock.timers.tick(1);
  assert.deepEqual(searches.map((s) => s.words), ["lofi beats"]);
  assert.equal(searcher.state.phase, "searching");
});

test("each key restarts the pause", () => {
  const { searcher, searches } = rig();
  searcher.typed("lo", true);
  mock.timers.tick(PAUSE_MS - 100);
  searcher.typed("lof", true);
  mock.timers.tick(PAUSE_MS - 100);
  assert.equal(searches.length, 0);
  mock.timers.tick(100);
  assert.deepEqual(searches.map((s) => s.words), ["lof"]);
});

test("one character never searches on the pause but does on Enter", () => {
  assert.equal(MIN_AUTO_CHARS, 2);
  const { searcher, searches } = rig();
  searcher.typed("a", true);
  assert.equal(searcher.state.phase, "idle");
  mock.timers.tick(PAUSE_MS * 2);
  assert.equal(searches.length, 0);
  searcher.submit("a");
  assert.deepEqual(searches.map((s) => s.words), ["a"]);
});

test("Enter searches at once and the pending pause does not search again", () => {
  const { searcher, searches } = rig();
  searcher.typed("daft punk", true);
  mock.timers.tick(200);
  searcher.submit("daft punk");
  assert.equal(searches.length, 1);
  mock.timers.tick(PAUSE_MS * 2);
  assert.equal(searches.length, 1);
});

test("only a key types by hand: a paste, a drop, an undo and a change with no type do not", () => {
  for (const t of ["insertText", "insertCompositionText", "insertFromComposition", "deleteContentBackward", "deleteByCut"]) assert.equal(typedByHand(t), true, t);
  for (const t of ["insertFromPaste", "insertFromDrop", "insertFromYank", "insertReplacementText", "historyUndo", "historyRedo", "delete", "", undefined]) assert.equal(typedByHand(t), false, String(t));
});

test("a paste of words starts no search after the pause, and Enter then starts it", () => {
  const { searcher, searches } = rig();
  searcher.pasted("hunter2 room secret", true);
  assert.equal(searcher.state.phase, "idle");
  mock.timers.tick(PAUSE_MS * 3);
  assert.equal(searches.length, 0);
  searcher.submit("hunter2 room secret");
  assert.deepEqual(searches.map((s) => s.words), ["hunter2 room secret"]);
});

test("what is typed after a paste waits too, until Enter or an empty box", () => {
  const { searcher, searches } = rig();
  searcher.pasted("hunter2", false);
  searcher.typed("hunter2", false);
  searcher.typed("hunter2 x", true);
  mock.timers.tick(PAUSE_MS * 3);
  assert.equal(searches.length, 0);
  searcher.typed("", true);
  searcher.typed("daft punk", true);
  mock.timers.tick(PAUSE_MS);
  assert.deepEqual(searches.map((s) => s.words), ["daft punk"]);
  searcher.pasted("daft punk live", true);
  assert.equal(searcher.state.phase, "idle");
  searcher.submit("daft punk live");
  searcher.typed("daft punk live 2007", true);
  mock.timers.tick(PAUSE_MS);
  assert.deepEqual(searches.map((s) => s.words), ["daft punk", "daft punk live", "daft punk live 2007"]);
});

test("Enter for the same words only opens the list", async () => {
  const { searcher, searches } = rig();
  searcher.submit("daft punk");
  searcher.submit("daft  punk ");
  assert.equal(searches.length, 1);
  searches[0].resolve([hit("aaaaaaaaaaa")]);
  await flush();
  searcher.escape();
  assert.equal(searcher.state.open, false);
  searcher.submit("daft punk");
  assert.equal(searches.length, 1);
  assert.equal(searcher.state.open, true);
});

test("results keep the order, pick no option, and are open", async () => {
  const { searcher, searches } = rig();
  searcher.submit("x y");
  searches[0].resolve([hit("aaaaaaaaaaa"), hit("bbbbbbbbbbb")]);
  await flush();
  const s = searcher.state;
  assert.equal(s.phase, "results");
  assert.deepEqual(s.hits.map((h) => h.id), ["aaaaaaaaaaa", "bbbbbbbbbbb"]);
  assert.equal(s.active, null);
  assert.equal(s.open, true);
  assert.equal(searcher.activeHit, null);
});

test("a newer search's answer wins when the older one answers last", async () => {
  const { searcher, searches } = rig();
  searcher.submit("first");
  searcher.submit("second");
  assert.equal(searches.length, 2);
  searches[1].resolve([hit("bbbbbbbbbbb")]);
  await flush();
  searches[0].resolve([hit("aaaaaaaaaaa")]);
  await flush();
  assert.equal(searcher.state.words, "second");
  assert.deepEqual(searcher.state.hits.map((h) => h.id), ["bbbbbbbbbbb"]);
});

test("an older search that fails late does not replace newer results", async () => {
  const { searcher, searches } = rig();
  searcher.submit("first");
  searcher.submit("second");
  searches[1].resolve([hit("bbbbbbbbbbb")]);
  searches[0].reject(new Error("boom"));
  await flush();
  assert.equal(searcher.state.phase, "results");
});

test("a failed search shows the backend's message", async () => {
  const { searcher, searches } = rig();
  searcher.submit("one");
  searches[0].reject(new Error("yt-dlp: ERROR: blocked"));
  await flush();
  assert.deepEqual(searcher.state, { phase: "failed", words: "one", message: "yt-dlp: ERROR: blocked" });
  searcher.submit("two");
  searches[1].reject("The search took longer than 20 seconds.");
  await flush();
  assert.equal(searcher.state.message, "The search took longer than 20 seconds.");
});

test("typing while a search runs stops it and waits for a new pause", async () => {
  const { searcher, searches, log } = rig();
  searcher.submit("one");
  searcher.typed("one two", true);
  assert.equal(log.cancels, 1);
  assert.equal(searcher.state.phase, "waiting");
  searches[0].resolve([hit("aaaaaaaaaaa")]);
  await flush();
  assert.equal(searcher.state.phase, "waiting");
});

test("move opens a closed list, steps, and wraps", async () => {
  const { searcher, searches } = rig();
  assert.equal(searcher.move("ArrowDown"), false);
  searcher.submit("x y");
  assert.equal(searcher.move("ArrowDown"), false);
  searches[0].resolve([hit("aaaaaaaaaaa"), hit("bbbbbbbbbbb"), hit("ccccccccccc")]);
  await flush();
  assert.equal(searcher.move("ArrowDown"), true);
  assert.equal(searcher.state.active, 0);
  assert.equal(searcher.activeHit.id, "aaaaaaaaaaa");
  searcher.move("ArrowUp");
  assert.equal(searcher.state.active, 2);
  searcher.move("ArrowDown");
  assert.equal(searcher.state.active, 0);
  searcher.move("ArrowDown");
  searcher.move("ArrowDown");
  searcher.move("ArrowDown");
  assert.equal(searcher.state.active, 0);
  searcher.blur();
  assert.equal(searcher.state.open, false);
  assert.equal(searcher.activeHit, null);
  assert.equal(searcher.move("ArrowDown"), true);
  assert.equal(searcher.state.open, true);
  assert.equal(searcher.state.active, 1);
});

test("move finds nothing to do in an empty result", async () => {
  const { searcher, searches } = rig();
  searcher.submit("none");
  searches[0].resolve([]);
  await flush();
  assert.equal(searcher.state.hits.length, 0);
  assert.equal(searcher.move("ArrowDown"), false);
});

test("Escape closes the list, then is not used", async () => {
  const { searcher, searches } = rig();
  searcher.submit("x y");
  searches[0].resolve([hit("aaaaaaaaaaa")]);
  await flush();
  assert.equal(searcher.escape(), true);
  assert.equal(searcher.state.open, false);
  assert.equal(searcher.escape(), false);
});

test("Escape stops a pending search, and a running one", () => {
  const { searcher, searches, log } = rig();
  searcher.typed("hello", true);
  assert.equal(searcher.escape(), true);
  assert.equal(searcher.state.phase, "idle");
  assert.equal(log.cancels, 0);
  mock.timers.tick(PAUSE_MS * 2);
  assert.equal(searches.length, 0);
  searcher.submit("hello");
  assert.equal(searcher.escape(), true);
  assert.equal(log.cancels, 1);
  assert.equal(searcher.state.phase, "idle");
  assert.equal(searcher.escape(), false);
});

test("reset forgets the results, and its answer never comes back", async () => {
  const { searcher, searches, log } = rig();
  searcher.submit("x y");
  searcher.reset();
  assert.equal(log.cancels, 1);
  searches[0].resolve([hit("aaaaaaaaaaa")]);
  await flush();
  assert.equal(searcher.state.phase, "idle");
});

test("thumbnails patch only the shown results", async () => {
  const { searcher, searches, thumbs } = rig();
  searcher.submit("first");
  searches[0].resolve([hit("aaaaaaaaaaa"), hit("bbbbbbbbbbb")]);
  await flush();
  assert.deepEqual([...thumbs.keys()], ["aaaaaaaaaaa", "bbbbbbbbbbb"]);
  thumbs.get("bbbbbbbbbbb")("data:image/jpeg;base64,QQ==");
  await flush();
  assert.deepEqual(searcher.state.hits.map((h) => h.thumb), [null, "data:image/jpeg;base64,QQ=="]);
  searcher.submit("second");
  thumbs.get("aaaaaaaaaaa")("data:image/jpeg;base64,late");
  await flush();
  assert.equal(searcher.state.phase, "searching");
  searches[1].resolve([hit("ccccccccccc")]);
  await flush();
  assert.deepEqual(searcher.state.hits.map((h) => h.thumb), [null]);
});

test("a thumbnail that fails or is missing leaves the box empty", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  const searcher = new Searcher({
    search: async () => [hit("aaaaaaaaaaa"), hit("bbbbbbbbbbb")],
    cancel() {},
    thumbnail: (id) => (id === "aaaaaaaaaaa" ? Promise.reject(new Error("x")) : Promise.resolve(null)),
    set() {},
  });
  searcher.submit("x y");
  await flush();
  assert.deepEqual(searcher.state.hits.map((h) => h.thumb), [null, null]);
});

test("nothing searches when YouTube links are off", () => {
  const { searcher, searches } = rig();
  searcher.typed("lofi beats", false);
  assert.equal(searcher.state.phase, "idle");
  mock.timers.tick(PAUSE_MS * 2);
  assert.equal(searches.length, 0);
});

test("turning links off, or typing a link or nothing, goes idle and stops a search", () => {
  const { searcher, searches, log } = rig();
  searcher.submit("lofi beats");
  searcher.typed("lofi beats", false);
  assert.equal(searcher.state.phase, "idle");
  assert.equal(log.cancels, 1);
  searcher.typed("lofi", true);
  searcher.typed("https://youtu.be/dQw4w9WgXcQ", true);
  assert.equal(searcher.state.phase, "idle");
  mock.timers.tick(PAUSE_MS * 2);
  assert.equal(searches.length, 1);
  searcher.typed("lofi", true);
  searcher.typed("", true);
  assert.equal(searcher.state.phase, "idle");
});

test("Enter on a link is not a search", () => {
  const { searcher, searches } = rig();
  searcher.submit("https://youtu.be/dQw4w9WgXcQ");
  searcher.submit("   ");
  assert.equal(searches.length, 0);
  assert.equal(searcher.state.phase, "idle");
});
