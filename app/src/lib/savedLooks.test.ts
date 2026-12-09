// Run with `npm test` (node --test).
import { test } from "node:test";
import assert from "node:assert/strict";
import { MAX_SAVED_NAME, cleanName, defaultName, emptyLabel, isWorn, keep, keepLabel, limitName, moreLabel, remove, rename, sameBytes, wearLabel, wearPatch } from "./savedLooks.ts";
import { DEFAULT_SETTINGS } from "./settings.ts";
import { hueByte } from "./look.ts";
import { DEFAULT_AVATAR } from "./avatar.ts";
import { SAUCER_SHAPES, decode as decodeSaucer, encode as encodeSaucer, fromAlien, fromOld, nearestOldSaucer } from "./saucer.ts";

const A = DEFAULT_SETTINGS.look;
const B = A.map((b, i) => (i === 0 ? 7 : b));
const EMPTY = DEFAULT_SETTINGS.savedLooks;
const S = encodeSaucer({ ...fromOld(fromAlien(DEFAULT_AVATAR)), hull: "ringed", trail: "comet", paint: hueByte(16, 4) });
const T = S.map((b, i) => (i === 0 ? (b + 1) % 7 : b));
const alien = (look) => ({ look, saucerLook: null });

test("a name is trimmed, at most 24 characters, and readable", () => {
  assert.equal(cleanName("  Party night "), "Party night");
  assert.equal(cleanName("x".repeat(40)), "x".repeat(MAX_SAVED_NAME));
  assert.equal(cleanName("\u{1f3b5}".repeat(30)), "\u{1f3b5}".repeat(24), "24 emoji are 24 characters");
  assert.equal(cleanName("   "), null);
  assert.equal(cleanName(""), null);
  assert.equal(cleanName("a\nb"), null, "a control character");
  assert.equal(cleanName("a‮b"), null, "a text direction override");
  assert.equal(cleanName("​ ​"), null, "nothing visible");
  assert.equal(cleanName("<b>Hi</b>"), "<b>Hi</b>", "markup is only text");
});

const FAMILY = "\u{1f469}\u200d\u{1f469}\u200d\u{1f467}\u200d\u{1f466}";
const FLAG = "\u{1f1fa}\u{1f1f8}";
const points = (s) => [...s].length;

test("a name cuts only between whole characters, and never past 24 code points", () => {
  const note = "\u{1f3b5}";
  assert.equal(note.length, 2, "an emoji is two UTF-16 units, which is why `maxlength` stopped at 12");
  assert.equal(cleanName(note.repeat(13)), note.repeat(13), "13 emoji survive whole");
  assert.equal(cleanName(note.repeat(24)), note.repeat(24), "24 emoji survive");
  assert.equal(cleanName(note.repeat(25)), note.repeat(24), "25 emoji are cut to 24");
  assert.equal(points(FAMILY), 7);
  assert.equal(cleanName(FAMILY.repeat(3)), FAMILY.repeat(3), "three families are 21 code points");
  assert.equal(cleanName(FAMILY.repeat(4)), FAMILY.repeat(3), "a fourth would be 28: it is dropped whole, not cut");
  assert.equal(cleanName(FLAG.repeat(12)), FLAG.repeat(12), "12 flags are 24 code points");
  assert.equal(cleanName(FLAG.repeat(13)), FLAG.repeat(12));
  assert.equal(cleanName("a".repeat(23) + FLAG), "a".repeat(23), "a flag that does not fit is dropped, never half kept");
  assert.equal(cleanName("e\u0301".repeat(13)), "e\u0301".repeat(12), "an accent stays on its letter: 24 code points of 12 characters");
});

test("the typed text is cut the same way and keeps its spaces", () => {
  assert.equal(limitName("Party "), "Party ", "a trailing space survives while typing");
  assert.equal(limitName(FAMILY.repeat(4)), FAMILY.repeat(3));
  assert.equal(limitName("x".repeat(40)), "x".repeat(MAX_SAVED_NAME));
  for (const raw of ["", FAMILY, FLAG.repeat(20), "e\u0301".repeat(30), "\u{1f3b5}".repeat(30)]) {
    assert.ok(points(limitName(raw)) <= 24, raw);
    assert.equal(raw.startsWith(limitName(raw)), true, "a cut keeps the start of what was typed");
  }
});

test("keeping a look fills a place and leaves the others alone", () => {
  const one = keep(EMPTY, 1, alien(A));
  assert.deepEqual(one, [null, { name: "Look 2", look: A, saucerLook: null }, null], "the saucer is kept as the alien's own: null");
  assert.deepEqual(EMPTY, [null, null, null], "the old slots are untouched");
  assert.notEqual(one[1].look, A, "the bytes are copied");
  // Saving over a place keeps its name.
  const named = rename(one, 1, "Party night");
  assert.deepEqual(keep(named, 1, alien(B)), [null, { name: "Party night", look: B, saucerLook: null }, null]);
  assert.equal(defaultName(2), "Look 3");
});

test("renaming needs a good name and a kept look", () => {
  const slots = keep(EMPTY, 0, alien(A));
  assert.equal(rename(slots, 0, "  Everyday ")[0].name, "Everyday");
  assert.equal(rename(slots, 0, "   "), null);
  assert.equal(rename(slots, 2, "Nope"), null, "nothing is kept there");
  assert.equal(rename(slots, 5, "Nope"), null);
});

test("deleting empties a place, and a place that is not one changes nothing", () => {
  const slots = keep(keep(EMPTY, 0, alien(A)), 2, alien(B));
  assert.deepEqual(remove(slots, 0), [null, null, { name: "Look 3", look: B, saucerLook: null }]);
  assert.equal(remove(slots, 3), slots);
  assert.equal(remove(slots, -1), slots);
});

test("a place holds what is being worn when its alien and its saucer are the same", () => {
  const slots = keep(EMPTY, 0, alien(A));
  assert.ok(isWorn(slots[0], alien(A)));
  assert.ok(!isWorn(slots[0], alien(B)));
  assert.ok(!isWorn(null, alien(A)));
  assert.ok(sameBytes([1, 2], [1, 2]) && !sameBytes([1, 2], [1, 2, 3]) && !sameBytes([1, 2], [1, 3]));
  const flying = keep(EMPTY, 0, { look: A, saucerLook: S });
  assert.deepEqual(flying[0], { name: "Look 1", look: A, saucerLook: S });
  assert.notEqual(flying[0].saucerLook, S, "the bytes are copied");
  assert.ok(isWorn(flying[0], { look: A, saucerLook: S }));
  assert.ok(!isWorn(flying[0], { look: A, saucerLook: T }), "another saucer is another look");
  assert.ok(!isWorn(flying[0], alien(A)), "a saucer of its own is not the alien's saucer");
  assert.ok(!isWorn(slots[0], { look: A, saucerLook: S }), "a place with no saucer is not worn over one");
});

test("wearing a place saves its alien and saucer, and the nearest an older build draws", () => {
  const flying = { name: "x", look: A, saucerLook: S };
  const patch = wearPatch(flying);
  assert.deepEqual(patch.look, A);
  assert.deepEqual(patch.avatar, DEFAULT_SETTINGS.avatar);
  const saucer = decodeSaucer(S, fromAlien(patch.avatar));
  assert.deepEqual(patch.saucerLook, encodeSaucer(saucer));
  assert.deepEqual(patch.saucer, nearestOldSaucer(saucer));
  assert.equal(SAUCER_SHAPES.hull[patch.saucerLook[0]].id, "ringed");
});

test("wearing a place saved with the alien's own saucer leaves no saucer, so the alien's own flies", () => {
  const patch = wearPatch({ name: "x", look: B, saucerLook: null });
  assert.equal(patch.saucer, null);
  assert.equal(patch.saucerLook, null);
  assert.deepEqual(patch.look, B);
});

test("wearing a place saved before the saucer look keeps the saucer flying", () => {
  const patch = wearPatch({ name: "x", look: B });
  assert.deepEqual(patch.look, B);
  assert.ok(!("saucer" in patch) && !("saucerLook" in patch), "the patch leaves both alone");
  const settings = { ...DEFAULT_SETTINGS, saucer: nearestOldSaucer(decodeSaucer(S, fromAlien(DEFAULT_SETTINGS.avatar))), saucerLook: S };
  const worn = { ...settings, ...patch };
  assert.deepEqual([worn.saucer, worn.saucerLook], [settings.saucer, S]);
  assert.ok(isWorn({ name: "x", look: B }, { look: B, saucerLook: S }), "it goes with any saucer");
  assert.ok(isWorn({ name: "x", look: B }, { look: B, saucerLook: null }));
});

test("a saucer look a place cannot read says nothing of the saucer", () => {
  const patch = wearPatch({ name: "x", look: A, saucerLook: new Array(70).fill(0) });
  assert.ok(!("saucer" in patch) && !("saucerLook" in patch), "more than 64 bytes");
});

test("each button says what it does", () => {
  const slot = { name: "Party night", look: A };
  assert.equal(wearLabel(1, slot, false), "Wear saved look 2, Party night");
  assert.equal(wearLabel(1, slot, true), "Wear saved look 2, Party night, wearing now");
  assert.equal(keepLabel(2), "Save the look you're wearing as saved look 3");
  assert.equal(emptyLabel(2), "Saved look 3 is empty");
  assert.equal(moreLabel(1), "More for saved look 2");
});
