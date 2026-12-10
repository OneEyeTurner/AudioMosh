// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  AIM, DEFAULT_LOOK, LASER_IMPACTS, LASER_TYPES, QUIET, SAY_GAP_MS, aimId, chain, easeInOutCubic, easeOutCubic, flightMs, hear,
  crowd, impactOf, innermost, laserLookOf, openMenu, originOf, parseAim, parseBusy, parseShot, route, seekedPlay, shotLine, speak, spread, toldSeat, traced,
  typeOf,
} from "./lasers.ts";

test("the byte order of types and impacts never changes, and a byte past the list reads as the default", () => {
  // The order is the persisted and shared format: a new one only goes at the end.
  assert.deepEqual([...LASER_TYPES], ["bolt", "beam", "zap", "ribbon", "comet", "beads", "arc"]);
  assert.deepEqual([...LASER_IMPACTS], ["soot", "burn", "crack", "sparkle", "ripple", "goo"]);
  assert.equal(typeOf(6), "arc");
  assert.equal(impactOf(5), "goo");
  for (const b of [7, 255, -1, 1.5, NaN]) {
    assert.equal(typeOf(b), "bolt", String(b));
    assert.equal(impactOf(b), "soot", String(b));
  }
});

test("you draw in your own look, and each friend in the look the room shares", () => {
  const mine = { laserType: 4, laserImpact: 3 };
  assert.deepEqual(laserLookOf({ idx: 2, laser: { kind: 0, impact: 0 } }, 2, mine), { type: "comet", impact: "sparkle" }, "yours before the echo");
  assert.deepEqual(laserLookOf({ idx: 5, laser: { kind: 2, impact: 5 } }, 2, mine), { type: "zap", impact: "goo" });
  assert.deepEqual(laserLookOf({ idx: 5, laser: { kind: 200, impact: 1 } }, 2, mine), { type: "bolt", impact: "burn" }, "a newer build's type");
  assert.deepEqual(laserLookOf({ idx: 5 }, 2, mine), DEFAULT_LOOK, "a member the room no longer lists");
  assert.deepEqual(DEFAULT_LOOK, { type: "bolt", impact: "soot" });
  assert.deepEqual(laserLookOf({ idx: 2 }, 2, { laserType: 9, laserImpact: 9 }), DEFAULT_LOOK, "a newer build's byte");
});

test("every aim the contract names parses and names its element's data-aim", () => {
  const cases = [
    ["mode", "mode"], ["stage", "stage"], ["skip", "skip"], ["seek:0", "seek"], ["seek:1000", "seek"],
    ["repeat:7", "repeat:7"], ["effects:4294967295", "effects:4294967295"], ["queue-row:42", "queue-row:42"],
    ["source:3/255", "source:3/255"], ["seat:3/255", "seat:3/255"], ["member:0", "member:0"],
    ["key:previous", "key:previous"], ["key:play-pause", "key:play-pause"], ["key:next", "key:next"],
    ["turns:sequence", "turns"], ["turns:pass", "turns"],
  ];
  for (const [wire, el] of cases) {
    const a = parseAim(wire);
    assert.ok(a, wire);
    assert.equal(aimId(a), el, wire);
  }
  assert.deepEqual(parseAim("seek:500"), { kind: "seek", permille: 500 });
  assert.deepEqual(parseAim("key:play-pause"), { kind: "key", action: "playPause" });
  assert.deepEqual(parseAim("turns:pass"), { kind: "turns", pass: true });
  assert.equal(AIM.key("playPause"), "key:play-pause", "the element and the wire agree");
});

test("an unknown kind or an argument out of range is ignored", () => {
  for (const bad of [
    "", "seat:1", "turns", "mode:1", "seek", "seek:1001", "seek:-1", "seek:5.5", "repeat:", "repeat:01", "repeat:4294967296",
    "repeat:1e3", "queue-row:x", "source:3", "source:256/0", "source:0/256", "source:1/2/3", "seat:256/0", "seat:0/1/2", "member:256", "member:-1",
    "key:stop", "key:toString", "key:constructor", "stage ", " skip", "turns:", "turns:1", "turns:skip",
  ]) {
    assert.equal(parseAim(bad), null, JSON.stringify(bad));
  }
});

test("a shot event parses at the boundary or is dropped", () => {
  assert.deepEqual(parseShot({ from: 3, aim: "skip" }), { from: 3, aim: { kind: "skip" } });
  for (const bad of [null, "skip", {}, { from: "3", aim: "skip" }, { from: 3.5, aim: "skip" }, { from: 256, aim: "skip" }, { from: 1, aim: "seat:1" }, { from: 1 }]) {
    assert.equal(parseShot(bad), null, JSON.stringify(bad));
  }
});

const room = (over = {}) => ({
  me: 0,
  host: 0,
  heir: null,
  nextHost: 1,
  term: 1,
  epoch: 9,
  mode: { kind: "queue" },
  stage: null,
  nowPlaying: null,
  members: [
    { idx: 0, name: "ada", sources: [], vote: null },
    { idx: 1, name: "bo", sources: [{ id: 0, label: "Spotify", kind: "apps" }], vote: null },
    { idx: 2, name: "cy", sources: [], vote: { member: 1, source: 0 } },
  ],
  queue: [
    { id: 7, owner: 1, title: "Neon Gravy", repeat: { kind: "off" } },
    { id: 8, owner: 2, title: "Crater Funk", repeat: { kind: "times", more: 2 } },
  ],
  ...over,
});

test("a hidden target falls back to the nearest container that holds it", () => {
  const v = room();
  assert.deepEqual(chain({ kind: "skip" }, 1, v), ["skip", "stage-bar", "stage"]);
  assert.deepEqual(chain({ kind: "seek", permille: 10 }, 1, v), ["seek", "stage-bar", "stage"]);
  assert.deepEqual(chain({ kind: "key", action: "next" }, 1, v), ["key:next", "stage-bar", "stage"]);
  // A row Open mode does not show lands on its owner's card.
  assert.deepEqual(chain({ kind: "queue-row", id: 8 }, 1, v), ["queue-row:8", "member:2", "queue"]);
  assert.deepEqual(chain({ kind: "queue-row", id: 99 }, 1, v), ["queue-row:99", "queue"], "a removed row keeps only its ghost and the list");
  assert.deepEqual(chain({ kind: "repeat", id: 7 }, 1, v), ["repeat:7", "queue-row:7", "member:1", "queue"]);
  const onStage = room({ nowPlaying: { entry: 7, key: { member: 1, source: 255 }, title: "Neon Gravy" } });
  assert.deepEqual(chain({ kind: "effects", id: 7 }, 1, onStage), ["effects:7", "stage-bar", "queue-row:7", "member:1", "queue"]);
  assert.deepEqual(chain({ kind: "source", member: 1, source: 0 }, 1, v), ["source:1/0", "member:1", "members"]);
  assert.deepEqual(chain({ kind: "member", idx: 2 }, 1, v), ["member:2", "members"]);
  assert.deepEqual(chain({ kind: "seat", member: 1, source: 0 }, 1, v), ["seat:1/0", "stage"]);
  assert.deepEqual(chain({ kind: "mode" }, 1, v), ["mode"]);
  assert.deepEqual(chain({ kind: "turns", pass: true }, 1, v), ["turns", "stage"], "Ready to play, else the stage");
});

test("a shot crosses the window in 220 to 420 ms by distance, eased out with no overshoot", () => {
  assert.equal(flightMs(0), 220);
  assert.equal(flightMs(800), 420);
  assert.equal(flightMs(3000), 420);
  assert.ok(flightMs(300) > flightMs(100));
  let last = -1;
  for (let i = -5; i <= 105; i++) {
    const t = i / 100;
    for (const ease of [easeOutCubic, easeInOutCubic]) {
      const e = ease(t);
      assert.ok(e >= 0 && e <= 1, `${ease.name}(${t}) = ${e}`);
    }
    const e = easeOutCubic(t);
    assert.ok(e >= last, "never turns back");
    last = e;
  }
  assert.equal(easeOutCubic(1), 1);
  assert.ok(easeOutCubic(0.5) > 0.5, "out: fast first");
});

test("every type traces from the shooter's alien and lands exactly on the target", () => {
  const from = { x: 120, y: 500 };
  for (const to of [{ x: 700, y: 140 }, { x: 120, y: 80 }, { x: 40, y: 520 }, { x: 121, y: 500 }]) {
    for (const type of LASER_TYPES) {
      for (const t of [0, 60, 333]) {
        for (const strand of route(type, from, to, 17, t)) {
          assert.deepEqual(strand[0], from, `${type} starts at the alien`);
          assert.deepEqual(strand.at(-1), to, `${type} ends on the target`);
          assert.deepEqual(traced(strand, 1).at(-1), to, `${type} traced to the end`);
          assert.deepEqual(traced(strand, 0).at(-1), from, `${type}'s head starts at the alien`);
        }
      }
    }
  }
});

test("an Arc bows up into open space, and a Ribbon has two strands", () => {
  const arc = route("arc", { x: 0, y: 300 }, { x: 400, y: 300 }, 1)[0];
  assert.ok(Math.min(...arc.map((p) => p.y)) < 300 - 50, "bows above a level shot");
  const high = route("arc", { x: 50, y: 180 }, { x: 320, y: 30 }, 1)[0];
  assert.ok(Math.min(...high.map((p) => p.y)) >= 8 - 1e-9, "stays in the window near its top");
  assert.equal(route("ribbon", { x: 0, y: 0 }, { x: 400, y: 0 }, 1).length, 2);
  assert.equal(route("bolt", { x: 0, y: 0 }, { x: 400, y: 0 }, 1).length, 1);
});

test("the live region reads one line every 3 s at most, newest first, and counts the rest", () => {
  let h = hear(QUIET, "bo skipped a song");
  let out = speak(h, 1000);
  assert.equal(out.text, "bo skipped a song", "the first line goes at once");
  h = hear(out.herald, "cy queued Neon Gravy");
  assert.equal(speak(h, 1000 + SAY_GAP_MS - 1), null, "waits for the gap");
  h = hear(hear(h, "dee looped Crater Funk"), "eli shared Spotify");
  out = speak(h, 1000 + SAY_GAP_MS);
  assert.equal(out.text, "eli shared Spotify, and 2 more changes");
  out = speak(hear(hear(out.herald, "a"), "b"), 1000 + 2 * SAY_GAP_MS);
  assert.equal(out.text, "b, and 1 more change");
  assert.equal(speak(out.herald, 1e9), null, "nothing waiting");
});

const witness = (over = {}) => ({ names: new Map([[5, "pip"]]), titles: new Map([[99, "Slow Orbit"]]), newcomers: new Set(), newSeats: new Set(), newRows: new Set(), skipped: null, toldRow: -1, spotlight: false, stageMs: 200000, ...over });

test("a screen reader hears who changed what, but not your own changes", () => {
  const v = room();
  assert.equal(shotLine(0, { kind: "skip" }, v, witness()), null, "you know what you did");
  assert.equal(shotLine(1, { kind: "skip" }, v, witness()), "bo skipped a song", "a song this window never saw leave");
  assert.equal(shotLine(1, { kind: "skip" }, v, witness({ skipped: "Neon Gravy" })), "bo skipped Neon Gravy");
  assert.equal(shotLine(1, { kind: "mode" }, v, witness()), "bo set the room to Queue mode");
  assert.equal(shotLine(2, { kind: "queue-row", id: 8 }, v, witness({ newRows: new Set([8]) })), "cy queued Crater Funk");
  const batch = room({ queue: [7, 9, 10, 11, 12].map((id) => ({ id, owner: id === 7 ? 1 : 3, title: "song " + id, repeat: { kind: "off" } })), members: [...room().members, { idx: 3, name: "dee", sources: [], vote: null }] });
  const dropped = new Set([9, 10, 11, 12]);
  assert.equal(shotLine(3, { kind: "queue-row", id: 12 }, batch, witness({ newRows: dropped })), "dee queued 4 songs", "rows dropped in together, one shot at the last");
  assert.equal(shotLine(3, { kind: "queue-row", id: 12 }, batch, witness({ newRows: dropped, toldRow: 10 })), "dee queued 2 songs", "rows told of before do not count again");
  assert.equal(shotLine(3, { kind: "queue-row", id: 12 }, batch, witness({ newRows: dropped, toldRow: 11 })), "dee queued song 12");
  assert.equal(shotLine(3, { kind: "queue-row", id: 10 }, batch, witness()), "dee moved song 10", "a row told of before moved, and counts no batch");
  assert.equal(shotLine(2, { kind: "queue-row", id: 99 }, v, witness()), "Slow Orbit left the queue");
  assert.equal(shotLine(2, { kind: "repeat", id: 8 }, v, witness()), "cy set Crater Funk to play 3 times");
  assert.equal(shotLine(2, { kind: "seek", permille: 500 }, v, witness()), "cy moved the song to 1:40");
  assert.equal(shotLine(2, { kind: "source", member: 1, source: 0 }, v, witness()), "cy voted for bo's Spotify");
  assert.equal(shotLine(1, { kind: "source", member: 1, source: 0 }, v, witness()), "bo shared Spotify");
  assert.equal(shotLine(1, { kind: "source", member: 1, source: 3 }, v, witness()), "bo stopped sharing");
  assert.equal(shotLine(1, { kind: "key", action: "next" }, room({ nowPlaying: { key: { member: 2, source: 0 }, title: "x" } }), witness()), "bo pressed Next on cy's player");
  assert.equal(shotLine(1, { kind: "key", action: "playPause" }, v, witness()), "bo pressed Play or pause");
});

test("a screen reader hears a move as a move, from the song's owner or the host", () => {
  const v = room({ me: 1 });
  assert.equal(shotLine(2, { kind: "queue-row", id: 8 }, v, witness()), "cy moved Crater Funk", "the owner moved a row already in the queue");
  assert.equal(shotLine(0, { kind: "queue-row", id: 8 }, v, witness()), "ada moved Crater Funk", "the host moved a friend's row");
  assert.equal(shotLine(2, { kind: "queue-row", id: 8 }, v, witness({ newRows: new Set([8]) })), "cy queued Crater Funk", "a row that came in a moment ago");
  assert.equal(shotLine(0, { kind: "queue-row", id: 8 }, v, witness({ newRows: new Set([8]) })), "ada moved Crater Funk", "only its owner adds a row, so the host moved it");
});

test("a screen reader hears round robin by its sequence, and a pass", () => {
  const song = { kind: "song" };
  const rule = { blocks: [], follows: "snake", each: 1, shuffle: false, slot: song, longSongMs: 600_000 };
  const turns = { rule, next: null, round: 1, now: [], at: 0, past: [], order: [0, 1, 2], onStage: 1, nextKey: null, marked: 0, slotsLeft: 1, phase: "playing", turnTimeMs: null, timeLeftMs: null };
  const rr = room({ me: 2, mode: { kind: "roundRobin", turnMs: 60_000 }, turns });
  assert.equal(shotLine(0, { kind: "mode" }, rr, witness()), "ada set the room to Round robin, ABBA · 1 song");
  assert.equal(shotLine(0, { kind: "mode" }, room({ me: 2, mode: { kind: "roundRobin", turnMs: 60_000 } }), witness()), "ada set the room to Round robin, 60 s turns", "a 0.4.0 host's");
  assert.equal(shotLine(0, { kind: "turns", pass: false }, rr, witness()), "ada changed the sequence");
  assert.equal(shotLine(1, { kind: "turns", pass: true }, rr, witness()), "bo passed the turn");
});

test("in Multi a screen reader hears who took, left or set a seat, and a stage change names no song", () => {
  const seat = { key: { member: 1, source: 0 }, title: "Spotify", level: 25 };
  const multi = room({ mode: { kind: "multi" }, nowPlaying: seat, seats: [seat] });
  assert.equal(shotLine(0, { kind: "seat", member: 1, source: 0 }, room({ me: 2, mode: { kind: "multi" }, seats: [seat] }), witness()), "ada set bo's seat to 25%");
  assert.equal(shotLine(1, { kind: "seat", member: 1, source: 0 }, multi, witness()), "bo set their seat to 25%");
  assert.equal(shotLine(1, { kind: "seat", member: 1, source: 0 }, multi, witness({ newSeats: new Set(["1:0"]) })), "bo put Spotify on stage", "a seat taken a moment ago");
  assert.equal(shotLine(0, { kind: "seat", member: 1, source: 0 }, room({ me: 2, mode: { kind: "multi" }, seats: [seat] }), witness({ newSeats: new Set(["1:0"]) })), "ada set bo's seat to 25%", "only its member takes a seat");
  assert.equal(shotLine(2, { kind: "seat", member: 2, source: 0 }, multi, witness()), "cy left the stage", "a seat gone since");
  assert.equal(shotLine(0, { kind: "seat", member: 2, source: 0 }, room({ me: 1, mode: { kind: "multi" }, seats: [seat] }), witness()), "ada took cy off the stage");
  assert.equal(shotLine(2, { kind: "stage" }, multi, witness()), "cy changed who is on stage");
  // One line tells of a take: the window drops the seat from `newSeats` once it has.
  const at = { kind: "seat", member: 1, source: 0 } as const;
  const fresh = new Set(["1:0"]);
  assert.equal(shotLine(1, at, multi, witness({ newSeats: fresh })), "bo put Spotify on stage");
  fresh.delete(toldSeat(1, at));
  assert.equal(shotLine(1, at, multi, witness({ newSeats: fresh })), "bo set their seat to 25%", "bo's level right after its take");
  assert.equal(toldSeat(1, { kind: "source", member: 1, source: 0 }), "1:0", "a share that took its seat on its own told of it");
  assert.equal(toldSeat(0, at), null, "the host's level uses up nobody's take");
  assert.equal(shotLine(2, { kind: "stage" }, room({ nowPlaying: seat }), witness()), "cy put Spotify on stage");
});

test("in Multi a press, a seek and a skip on the second seat neither name nor aim at the first", () => {
  // bo's queue holds seat 1 with a 200 s track, ada's own queue seat 2 with a 120 s one, and cy listens.
  const bo = { key: { member: 1, source: 255 }, entry: 7, title: "Neon Gravy", durationMs: 200000, level: 100 };
  const ada = { key: { member: 0, source: 255 }, entry: 9, title: "Moon Taffy", durationMs: 120000, level: 100 };
  const v = room({ me: 2, mode: { kind: "multi" }, nowPlaying: bo, seats: [bo, ada] });
  // bo presses Next on ada's seat. The shot cannot say which seat, so the line names no player and
  // the laser lands on the stage.
  assert.equal(shotLine(1, { kind: "key", action: "next" }, v, witness()), "bo pressed Next");
  assert.deepEqual(chain({ kind: "key", action: "next" }, 1, v), ["stage"]);
  assert.equal(shotLine(1, { kind: "skip" }, v, witness()), "bo skipped a song");
  assert.deepEqual(chain({ kind: "skip" }, 1, v), ["stage"]);
  // ada seeks her own track to half: a seek comes from the queue's owner, so it is her seat's.
  const seek = { kind: "seek", permille: 500 };
  assert.equal(seekedPlay(v, 0), ada);
  assert.equal(shotLine(0, seek, v, witness({ stageMs: ada.durationMs })), "ada moved the song to 1:00");
  assert.deepEqual(chain(seek, 0, v), ["seat:0/255 seek", "seat:0/255 stage-bar", "seat:0/255", "stage"]);
  assert.equal(innermost("seat:0/255 seek"), "seek");
  assert.equal(seekedPlay(v, 2), null, "cy holds no seat");
  assert.deepEqual(chain(seek, 2, v), ["stage"]);
  // Outside Multi the stage is the one player.
  assert.equal(seekedPlay(room({ nowPlaying: bo }), 0), bo);
});

test("the live region skips what the room already announces, and words member changes", () => {
  const v = room({ me: 1 });
  assert.equal(shotLine(1, { kind: "source", member: 1, source: 3 }, room(), witness({ spotlight: true })), null, "the spotlight toast says the stage is free");
  assert.equal(shotLine(0, { kind: "member", idx: 2 }, room({ me: 1, host: 2 }), witness()), null, "Make host now has its own toast");
  assert.equal(shotLine(0, { kind: "member", idx: 5 }, v, witness()), "ada removed pip");
  assert.equal(shotLine(0, { kind: "member", idx: 2 }, room({ me: 1, heir: 2 }), witness()), "ada made cy the next host");
  assert.equal(shotLine(0, { kind: "member", idx: 2 }, v, witness({ newcomers: new Set([2]) })), "ada let cy in");
});

test("busy events parse at the boundary", () => {
  assert.deepEqual(parseBusy([{ member: 1, menu: "library" }, { member: 2, menu: "jukebox" }, { member: 1, menu: "settings" }]), [
    { member: 1, menu: "settings" },
    { member: 2, menu: "other" },
  ]);
  assert.deepEqual(parseBusy([null, { member: "1", menu: "share" }, { member: 300, menu: "share" }, { menu: "share" }]), []);
  assert.deepEqual(parseBusy("nope"), []);
});

test("the open menu is the one on top, spots spread side by side, and one tag names them all", () => {
  const none = { temperament: false, settings: false, library: false, favorites: false, share: false, invite: false, sequencer: false };
  assert.equal(openMenu(none), null);
  assert.equal(openMenu({ ...none, share: true }), "share");
  assert.equal(openMenu({ ...none, sequencer: true }), "sequencer");
  assert.equal(openMenu({ ...none, favorites: true }), "favorites");
  assert.equal(openMenu({ ...none, invite: true, settings: true }), "settings");
  assert.equal(openMenu({ ...none, temperament: true }), "temperament");
  assert.equal(openMenu({ ...none, settings: true, temperament: true }), "temperament", "the sheet over Settings");
  assert.deepEqual([0, 1, 2, 3].map((i) => spread(i)), [0, 46, -46, 92]);
  assert.deepEqual([["bo"], ["bo", "cy"], ["bo", "cy", "di"]].map(crowd), ["bo", "bo, cy", "bo + 2"]);
});

test("a laser starts at the alien at work, else at its saucer when it shows, else at a card, else the crew button", () => {
  const shown = (name, kind) => ({ name, kind, laidOut: true, shows: true });
  const out = (name, kind) => ({ name, kind, laidOut: true, shows: false });
  const gone = (name, kind) => ({ name, kind, laidOut: false, shows: false });
  const from = (spots, home = false) => originOf(spots, home)?.name ?? null;
  // Page order: Everyone here, then the row in Ready to play, then the sky, then the crew button.
  const room = [shown("list", "card"), shown("row", "card"), shown("saucer", "saucer"), shown("crew", "crew")];
  assert.equal(from([...room, shown("work", "work")]), "work", "at work in a menu");
  assert.equal(from([...room, shown("work", "work")], true), "saucer", "home passes over the alien at work");
  assert.equal(from(room), "saucer", "the saucer that shows comes before the cards ahead of it in the page");
  assert.equal(from([gone("work", "work"), ...room]), "saucer", "an alien at work with no box is not a place to start");
  assert.equal(from([gone("list", "card"), shown("row", "card"), out("saucer", "saucer"), shown("crew", "crew")]), "row", "the saucer off screen, the row in view");
  assert.equal(from([shown("list", "card"), shown("row", "card"), out("saucer", "saucer"), shown("crew", "crew")]), "list", "the saucer under the open Everyone here panel: the avatar on the panel");
  assert.equal(from([out("row", "card"), gone("saucer", "saucer"), shown("crew", "crew")]), "row", "a row scrolled out of its list still says which way");
  assert.equal(from([gone("list", "card"), gone("row", "card"), gone("saucer", "saucer"), shown("crew", "crew")]), "crew", "none laid out: the crew button");
  assert.equal(from([gone("saucer", "saucer"), gone("crew", "crew")]), null, "nothing here at all");
});
