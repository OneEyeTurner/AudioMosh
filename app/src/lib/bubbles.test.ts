// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  ANNOUNCE_GAP_MS, BUBBLE_MS, EMPTY_BOARD, LOG_MAX, FRESH_LIMITS, MAX_GRAPHEME_CHARS, MAX_POPS, MAX_WORDS,
  PICKER_ORDER, REACTION_MS, REACTIONS, hostCantShow, reactionInfo, REACT_BURST, REACT_EVERY_MS, TYPED_EVERY_MS, TYPED_MARGIN_MS, addLine, announces, byHand, countsUnread, emptyText, lineOf, shownLines,
  clean, expire, graphemes, nextExpiry, reactWait, reacted, receive, relive, spoken, typed,
  typedWait, wordsOk,
} from "./bubbles.ts";
import { DEFAULT_AVATAR } from "./avatar.ts";
import { fromOld } from "./look.ts";

const ALIEN = fromOld(DEFAULT_AVATAR);

const RUST = readFileSync(new URL("../../../crates/mosh-core/src/chatter.rs", import.meta.url), "utf8");
const rustConst = (name) => Number(RUST.match(new RegExp(`pub const ${name}: \\w+ = ([0-9_]+);`))[1].replaceAll("_", ""));

test("the limits are mosh-core's", () => {
  assert.equal(MAX_WORDS, rustConst("MAX_WORDS_GRAPHEMES"));
  assert.equal(MAX_GRAPHEME_CHARS, rustConst("MAX_GRAPHEME_CHARS"));
  assert.equal(BUBBLE_MS, rustConst("BUBBLE_MS"));
  assert.equal(TYPED_EVERY_MS, rustConst("TYPED_EVERY_MS"));
  assert.equal(REACT_BURST, rustConst("REACT_BURST"));
  assert.equal(REACT_EVERY_MS, rustConst("REACT_EVERY_MS"));
});

test("the reactions are mosh-core's, in order, each with its own label", () => {
  const body = RUST.match(/impl Reaction \{[\s\S]*?pub fn name\(self\)[\s\S]*?\[([\s\S]*?)\]\[self as usize\]/)[1];
  const names = [...body.matchAll(/"([a-zA-Z]+)"/g)].map((m) => m[1]);
  assert.deepEqual(REACTIONS.map((r) => r.name), names);
  assert.deepEqual(REACTIONS.slice(10).map((r) => r.name), ["headbang", "dizzy", "hype"]);
  assert.equal(new Set(REACTIONS.map((r) => r.label)).size, REACTIONS.length);
  assert.deepEqual(REACTIONS.filter((r) => r.scene).map((r) => r.name), ["tractorBeam", "flyby"]);
});

test("the picker lists every reaction once, the emoji ones first and the scenes last", () => {
  assert.deepEqual([...PICKER_ORDER].sort(), REACTIONS.map((r) => r.name).sort());
  assert.deepEqual(PICKER_ORDER.slice(-2), ["tractorBeam", "flyby"]);
  assert.deepEqual(PICKER_ORDER.slice(8, 11), ["headbang", "dizzy", "hype"]);
  assert.equal(reactionInfo("dizzy").emoji, "😵\u200D💫");
});

test("each reaction came with mosh-core's protocol for it", () => {
  const body = RUST.match(/pub fn since\(self\) -> Version \{\s*match self \{([\s\S]*?)\n {8}\}/)[1];
  const since = {};
  for (const arm of body.split(/,\s*\n/)) {
    const v = /Version::V(\d+)/.exec(arm);
    for (const m of arm.matchAll(/Reaction::([A-Za-z]+)/g)) since[m[1][0].toLowerCase() + m[1].slice(1)] = Number(v[1]);
  }
  assert.deepEqual(Object.fromEntries(REACTIONS.map((r) => [r.name, r.since])), since);
});

test("a guest of a host on audiomosh/23 has headbang, dizzy and hype dimmed, each saying why", () => {
  const dimmed = PICKER_ORDER.filter((name) => hostCantShow(name, 23));
  assert.deepEqual(dimmed, ["headbang", "dizzy", "hype"]);
  assert.equal(hostCantShow("hype", 23), "Your host's AudioMosh is older, so it can't show Hype.");
  assert.deepEqual(PICKER_ORDER.filter((name) => hostCantShow(name, 20)), dimmed);
  assert.deepEqual(PICKER_ORDER.filter((name) => hostCantShow(name, 28)), []);
});

test("a reaction nobody knows shows as the first one, and a screen reader hears the new ones by name", () => {
  assert.equal(reactionInfo("no such reaction").name, "alien");
  assert.equal(spoken({ id: 1, from: 2, auto: false, kind: "react", reaction: "headbang", feeling: "plain" }, "ada", false), "ada reacted: Headbang");
});

const words = (id, from, text) => ({ id, from, auto: false, kind: "words", text });
const quip = (id, from, text) => ({ id, from, auto: true, kind: "quip", text });
const felt = (v, feeling) => ({ ...v, feeling });
const react = (id, from, reaction) => ({ id, from, auto: false, kind: "react", reaction });

test("a bubble keeps its feeling on the board, and an unknown one shows plain", () => {
  let b = receive(EMPTY_BOARD, felt(words(1, 0, "hi"), "smug"), 0);
  b = receive(b, felt(quip(2, 1, "Mm."), "chill"), 0);
  assert.deepEqual(b.bubbles.map((s) => [s.from, s.feeling]), [[0, "smug"], [1, "chill"]]);
  b = receive(b, felt(quip(3, 1, "Hm."), "shocked"), 0);
  assert.equal(b.bubbles.find((s) => s.from === 1).feeling, "plain");
  b = receive(b, words(4, 0, "no feeling field"), 0);
  assert.equal(b.bubbles.find((s) => s.from === 0).feeling, "plain");
});

test("each alien shows its newest bubble, and every bubble goes after its time", () => {
  let b = receive(EMPTY_BOARD, words(1, 0, "hi"), 0);
  b = receive(b, quip(2, 1, "New song!"), 100);
  b = receive(b, words(3, 0, "again"), 200);
  assert.deepEqual(b.bubbles.map((s) => [s.from, s.text]), [[1, "New song!"], [0, "again"]]);
  assert.equal(nextExpiry(b), 100 + BUBBLE_MS);
  assert.equal(expire(b, 100 + BUBBLE_MS - 1), b, "nothing gone yet: the same board");
  b = expire(b, 100 + BUBBLE_MS);
  assert.deepEqual(b.bubbles.map((s) => s.id), [3]);
  b = expire(b, 200 + BUBBLE_MS);
  assert.deepEqual(b, EMPTY_BOARD);
  assert.equal(nextExpiry(b), null);
});

test("reactions stack over their alien, a few at most, beside its bubble", () => {
  let b = receive(EMPTY_BOARD, words(1, 0, "hi"), 0);
  for (let i = 0; i < MAX_POPS + 2; i++) b = receive(b, react(10 + i, 0, "ufo"), i);
  b = receive(b, react(20, 1, "tractorBeam"), 9);
  assert.deepEqual(b.pops.filter((p) => p.from === 0).map((p) => p.id), [12, 13, 14]);
  assert.equal(b.bubbles.length, 1, "a reaction leaves the bubble");
  b = expire(b, 9 + REACTION_MS);
  assert.deepEqual(b.pops, []);
});

test("words are cleaned and counted as the host does", () => {
  assert.equal(clean("  hi\nthere\t you  "), "hi there you");
  assert.equal(clean("a\u202Eb\u2066c\u0007d"), "abcd");
  assert.equal(clean("one\u2028two"), "one two");
  assert.equal(clean("שלום\u200F!"), "שלום\u200F!", "direction marks stay");
  assert.equal(graphemes("👨\u200D👩\u200D👧\u200D👦e\u0301"), 2);
  assert.ok(wordsOk("a".repeat(MAX_WORDS)));
  assert.ok(!wordsOk("a".repeat(MAX_WORDS + 1)));
  assert.ok(wordsOk("👨\u200D👩\u200D👧\u200D👦".repeat(MAX_WORDS)));
  for (const empty of ["", "   ", "\n\t", "\u202E\u2066", "\u200B\uFE0F", " \u2060 ", "\u200B \u200B", "\uFE0F \u2060", "\u3164 \u3164", "\u2800", "\u2800 \u2800"]) {
    assert.ok(!wordsOk(empty), JSON.stringify(empty));
  }
  // The longest common emoji is one character; a letter under a pile of marks is refused.
  assert.ok(wordsOk("👩🏽\u200D❤\uFE0F\u200D💋\u200D👨🏿"));
  assert.ok(wordsOk("a" + "\u0301".repeat(MAX_GRAPHEME_CHARS - 1)));
  assert.ok(!wordsOk("a" + "\u0301".repeat(MAX_GRAPHEME_CHARS)));
  assert.ok(!wordsOk("a" + "\u0301\u0316".repeat(255)));
});

test("the UI waits as the host's floor does", () => {
  let l = FRESH_LIMITS;
  assert.equal(typedWait(l, 1000), 0);
  l = typed(l, 1000);
  // A little longer than the host, so the next line never reaches it early.
  assert.equal(typedWait(l, 1000 + TYPED_EVERY_MS), TYPED_MARGIN_MS);
  assert.equal(typedWait(l, 1000 + TYPED_EVERY_MS + TYPED_MARGIN_MS), 0);
  // Three reactions at once, then one every 2 s.
  let r = FRESH_LIMITS;
  for (let i = 0; i < REACT_BURST; i++) r = reacted(r, 5000);
  assert.equal(reacted(r, 5000), null);
  assert.equal(reactWait(r, 5000), REACT_EVERY_MS);
  assert.equal(reacted(r, 5000 + REACT_EVERY_MS - 1), null);
  r = reacted(r, 5000 + REACT_EVERY_MS);
  assert.ok(r);
  assert.equal(reacted(r, 5000 + REACT_EVERY_MS), null);
  // A long rest refills the burst.
  assert.equal(reactWait(r, 5000 + 10 * REACT_EVERY_MS), 0);
});

test("a screen reader hears typed words always and the rest a little at a time", () => {
  assert.equal(spoken(words(1, 2, "hi"), "ann", false), "ann says: hi");
  assert.equal(spoken(words(1, 2, "hi"), "ann", true), "You said: hi");
  assert.equal(spoken(quip(1, 2, "New song!"), "ann", false), "ann's alien says: New song!");
  assert.equal(spoken(react(1, 2, "tractorBeam"), "ann", false), "ann reacted: Tractor beam");
  // A feeling is said as a word before the text, for words and for the alien's own lines.
  assert.equal(spoken(felt(words(1, 2, "called it"), "smug"), "ann", false), "ann says, smug: called it");
  assert.equal(spoken(felt(words(1, 2, "called it"), "smug"), "ann", true), "You said, smug: called it");
  assert.equal(spoken(felt(quip(1, 2, "Mm."), "chill"), "bo", false), "bo's alien says, chill: Mm.");
  assert.equal(spoken(felt(quip(1, 2, "Mm."), "wholesome"), "bo", true), "Your alien says, wholesome: Mm.");
  assert.equal(spoken(felt(words(1, 2, "hi"), "plain"), "ann", false), "ann says: hi", "plain says nothing extra");
  assert.equal(spoken(felt(react(1, 2, "ufo"), "plain"), "ann", false), "ann reacted: UFO");
  assert.ok(announces(words(1, 2, "hi"), 0, 1));
  assert.ok(!announces(quip(1, 2, "x"), 0, ANNOUNCE_GAP_MS - 1));
  assert.ok(announces(quip(1, 2, "x"), 0, ANNOUNCE_GAP_MS));
  assert.ok(announces(react(1, 2, "ufo"), null, 0));
  // The same line twice is still heard twice, and a third time too.
  const once = relive("", "ann says: hi");
  const twice = relive(once, "ann says: hi");
  assert.notEqual(twice, once);
  assert.notEqual(relive(twice, "ann says: hi"), twice);
  assert.equal(twice.trim(), "ann says: hi");
});

test("the chat history keeps the last 50 lines, a reaction as its emoji and name", () => {
  const w = lineOf(words(1, 2, "hello"), "ann", ALIEN, 1000);
  assert.deepEqual(w, { from: 2, name: "ann", look: ALIEN, text: "hello", at: 1000, auto: false, kind: "words" });
  assert.equal(lineOf(react(1, 2, "headbang"), "ann", ALIEN, 5).text, "\u{1F918} Headbang");
  assert.equal(lineOf(quip(1, 2, "New song!"), "ann", ALIEN, 5).auto, true);
  let log = [];
  for (let i = 0; i < LOG_MAX + 20; i++) log = addLine(log, lineOf(words(i, 2, `line ${i}`), "ann", ALIEN, i));
  assert.equal(log.length, LOG_MAX);
  assert.equal(log[0].text, "line 20");
  assert.equal(log.at(-1).text, `line ${LOG_MAX + 19}`);
});

test("a new host's bubbles count ids from 0 again, and the history still lists every line once", () => {
  let log = [];
  for (const id of [0, 1, 2, 0, 1]) log = addLine(log, lineOf(words(id, 2, `id ${id}`), "ann", ALIEN, 0));
  assert.deepEqual(log.map((l) => l.seq), [1, 2, 3, 4, 5]);
});

const reply = (id, from, text) => ({ id, from, auto: true, kind: "reply", text, to: 1 });

test("hand only lists typed words and reactions, and counts only those as unread", () => {
  const sent = [words(1, 2, "hi"), quip(2, 3, "New song!"), reply(3, 3, "agreed"), react(4, 2, "hype")];
  let log = [];
  for (const b of sent) log = addLine(log, lineOf(b, "ann", ALIEN, b.id));
  assert.deepEqual(shownLines(log, false).map((l) => l.kind), ["words", "quip", "reply", "react"]);
  assert.deepEqual(shownLines(log, true).map((l) => l.kind), ["words", "react"]);
  assert.deepEqual(log.filter((l) => countsUnread(l, true)).map((l) => l.kind), ["words", "react"]);
  assert.equal(log.filter((l) => countsUnread(l, false)).length, 4);
  assert.equal(log.length, 4, "the list keeps every line");
  assert.equal(byHand({ kind: "somethingNew" }), false);
});

test("with every line hidden the empty text says how many", () => {
  const log = [quip(1, 3, "a"), reply(2, 3, "b")].map((b, i) => ({ ...lineOf(b, "ann", ALIEN, i), seq: i + 1 }));
  assert.equal(shownLines(log, true).length, 0);
  assert.match(emptyText(log, true), /No typed words or reactions yet\. 2 automated lines are hidden\./);
  assert.match(emptyText([], true), /Nothing said yet/);
});
