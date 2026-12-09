// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  BONK, BeatClock, CRIES, CROWD_CRIES, DANCES, DROP_BEATS, INSPIRED, OOF, PERFORMER_COOL_S, SECTION_MS, SLOT_MS, Schedule, armsFor, beatKey, crashCries,
  crowdCry, cryFor, dance, patternFor, patternOdds, pickSlot, planFor, playSeed, roomSeed, scheduleKey, sectionAt, seedFor, slotAt, songMood,
  timed,
} from "./dance.ts";
import { PATTERNS } from "./flight.ts";
import { MOVES, RARITIES, RARITY, shareOf } from "./moves.ts";
import { freshPose } from "./pose.ts";
import { makeRoll } from "./roll.ts";

const roll = makeRoll("party-7f3a|q4#1");
const room = (n, lovers = [], away = []) => Array.from({ length: n }, (_, idx) => ({ idx, loves: lovers.includes(idx), away: away.includes(idx) }));
const near = (got, want, tol, what) => assert.ok(Math.abs(got - want) <= tol, `${what}: ${got} is not within ${tol} of ${want}`);

/** The first `n` slots of a schedule. */
const picks = (s, n) => Array.from({ length: n }, (_, i) => s.at(i));
const sameShow = (a, b) => (a === null || b === null ? a === b : a.slot === b.slot && a.who === b.who && a.crew === b.crew && a.move === b.move && a.cue === b.cue);

test("a song position cuts into 4 s slots, 16 s sections and a 500 ms beat key", () => {
  assert.deepEqual([0, 3999, 4000, 12_345].map(slotAt), [0, 0, 1, 3]);
  assert.deepEqual([0, 15_999, 16_000, 40_000].map(sectionAt), [0, 0, 1, 2]);
  assert.deepEqual([0, 499, 500, 1250].map(beatKey), [0, 0, 1, 2]);
  assert.equal(slotAt(-50), 0, "before the start is the first slot");
  assert.equal(SECTION_MS / SLOT_MS, 4);
});

test("a late joiner computes the same showpiece schedule as a page that watched from the start", () => {
  const members = room(8, [1, 4]);
  const watched = new Schedule(roll, members);
  const seen = picks(watched, 300);
  // Joined 4 s in, then 10 minutes in: it asks for a late slot first and still gets the same list.
  const joined = new Schedule(makeRoll("party-7f3a|q4#1"), room(8, [1, 4]));
  const late = new Schedule(makeRoll("party-7f3a|q4#1"), room(8, [1, 4]));
  assert.ok(sameShow(late.at(150), seen[150]));
  assert.ok(sameShow(late.at(299), seen[299]));
  for (let s = 0; s < 300; s++) assert.ok(sameShow(joined.at(s), seen[s]), `slot ${s}`);
  for (let s = 299; s >= 0; s--) assert.ok(sameShow(late.at(s), seen[s]), `slot ${s} asked backwards`);
  assert.ok(seen.filter(Boolean).length > 50, "the schedule has showpieces to compare");
});

test("a late joiner computes the same swarm pattern for every section, mood and share of lovers", () => {
  for (const mood of ["quiet", "loud", "drop"])
    for (const love of [0, 0.25, 1]) {
      const a = Array.from({ length: 120 }, (_, s) => patternFor(s, mood, love, roll).id);
      const b = Array.from({ length: 120 }, (_, s) => patternFor(s, mood, love, makeRoll("party-7f3a|q4#1")).id);
      assert.deepEqual(a, b);
    }
  assert.notDeepEqual(
    Array.from({ length: 40 }, (_, s) => patternFor(s, "loud", 0.5, roll).id),
    Array.from({ length: 40 }, (_, s) => patternFor(s, "loud", 0.5, makeRoll("party-7f3a|q4#2")).id),
    "the next play of the same song rolls other patterns",
  );
});

test("the rarities' shares over a long schedule match their odds, and so does each move's", () => {
  const s = new Schedule(roll, room(8, [1, 4]));
  const shows = picks(s, 40_000).filter(Boolean);
  const rarityShare = (r) => shows.filter((p) => p.move.rarity === r).length / shows.length;
  near(rarityShare("uncommon"), 10 / 16, 0.012, "uncommon share");
  near(rarityShare("rare"), 5 / 16, 0.012, "rare share");
  near(rarityShare("legendary"), 1 / 16, 0.008, "legendary share");
  for (const mv of MOVES) near(shows.filter((p) => p.move === mv).length / shows.length, shareOf(mv), 0.012, `${mv.name}'s share`);
  assert.equal(RARITIES.reduce((sum, r) => sum + RARITY[r].odds, 0), 1);
  // A quiet room, nobody loving the song, plays the same shares less often.
  const calm = picks(new Schedule(roll, room(8)), 40_000).filter(Boolean);
  near(calm.length / 40_000, 0.15, 0.01, "shows a slot with no lover");
  near(shows.length / 40_000, 0.4, 0.015, "shows a slot with a lover");
});

test("the swarm patterns come out at their odds for a calm bar, a loud one and a drop", () => {
  for (const [mood, love] of [["quiet", 0], ["quiet", 0.25], ["loud", 0.25], ["loud", 1], ["drop", 0.5]]) {
    const n = 30_000, count = new Map();
    for (let s = 0; s < n; s++) { const id = patternFor(s, mood, love, roll).id; count.set(id, (count.get(id) ?? 0) + 1); }
    for (const { pattern, odds } of patternOdds(mood, love)) near((count.get(pattern.id) ?? 0) / n, odds, 0.012, `${pattern.name} in a ${mood} bar with ${love} loving`);
  }
  const drift = patternOdds("quiet", 0.25).find((p) => p.pattern.id === "drift");
  near(drift.odds, 4 / 14.5, 1e-9, "Drift is 4 of 14.5 in a calm bar with lovers");
  const sum = patternOdds("loud", 0.5).reduce((s, p) => s + p.odds, 0);
  near(sum, 1, 1e-9, "the odds add up");
});

test("the fan club never plays when nobody loves the song, and the pit grows with the love", () => {
  for (let s = 0; s < 4000; s++) assert.notEqual(patternFor(s, "loud", 0, roll).id, "fans");
  const moshShare = (love) => patternOdds("loud", love).find((p) => p.pattern.id === "mosh").odds;
  assert.ok(moshShare(1) > moshShare(0.5) && moshShare(0.5) > moshShare(0));
  assert.ok(patternOdds("quiet", 0.5).find((p) => p.pattern.id === "mosh").odds < moshShare(0.5), "calm bars rarely mosh");
  assert.equal(PATTERNS.length, 7);
});

test("a performer rests 20 s, a move rests its rarity's cooldown, and a crew saucer is another member", () => {
  const members = room(8, [2]);
  const s = new Schedule(roll, members), slotS = SLOT_MS / 1000;
  const shows = picks(s, 6000).filter(Boolean);
  assert.ok(shows.length > 1000);
  for (let i = 0; i < shows.length; i++)
    for (let j = i + 1; j < shows.length; j++) {
      const a = shows[i], b = shows[j], gap = (b.slot - a.slot) * slotS;
      if (gap >= RARITY.legendary.coolS) break;
      if (a.move === b.move) assert.ok(gap >= RARITY[a.move.rarity].coolS, `${a.move.name} came again after ${gap} s`);
      if (gap < PERFORMER_COOL_S) for (const x of [a.who, a.crew]) if (x !== null) assert.ok(x !== b.who && x !== b.crew, `member ${x} was busy`);
    }
  for (const p of shows) {
    assert.equal(p.move.crew ? p.crew !== null : p.crew === null, true, `${p.move.name} crews only when it takes two`);
    assert.notEqual(p.crew, p.who);
  }
  assert.ok(shows.some((p) => p.crew !== null), "some moves take two");
});

test("an away member never performs or crews, and a lover is three times as likely to perform", () => {
  const members = room(6, [1], [3]);
  const shows = picks(new Schedule(roll, members), 30_000).filter(Boolean);
  for (const p of shows) assert.ok(p.who !== 3 && p.crew !== 3);
  // Picked on their own, with nobody resting, the lover's weight is 3 of 3 + 4.
  const alone = Array.from({ length: 30_000 }, (_, s) => pickSlot(s, members, [], roll)).filter(Boolean);
  near(alone.filter((p) => p.who === 1).length / alone.length, 3 / 7, 0.012, "a lover's share of the performers");
  // Through a schedule the lover rests like anyone else, so it performs more than the others, not three times as often.
  const count = (i) => shows.filter((p) => p.who === i).length;
  const others = [0, 2, 4, 5].map(count);
  assert.ok(count(1) > 1.3 * (others.reduce((a, b) => a + b, 0) / others.length));
});

test("one member alone has no crew, so the moves that take two do not play", () => {
  const shows = picks(new Schedule(roll, room(1, [0])), 6000).filter(Boolean);
  assert.ok(shows.length > 500, "a lone member rests 20 s after each, so shows come less often");
  assert.ok(shows.every((p) => !p.move.crew && p.crew === null && p.who === 0));
  assert.equal(pickSlot(5, room(3, [], [0, 1, 2]), [], roll), null, "an empty room has no show");
  assert.equal(pickSlot(5, [], [], roll), null);
});

test("a room whose members or loves change reshapes its schedule the same way on every screen", () => {
  const a = room(6, [1]), b = room(6, [1, 2]);
  assert.notEqual(scheduleKey("s", a), scheduleKey("s", b));
  assert.notEqual(scheduleKey("s", a), scheduleKey("s", room(6, [1], [4])));
  assert.notEqual(scheduleKey("s", a), scheduleKey("t", a));
  assert.equal(scheduleKey("s", a), scheduleKey("s", room(6, [1])));
  const one = picks(new Schedule(roll, b), 120), two = picks(new Schedule(makeRoll("party-7f3a|q4#1"), room(6, [1, 2])), 120);
  assert.ok(one.every((p, i) => sameShow(p, two[i])));
  assert.ok(!one.every((p, i) => sameShow(p, picks(new Schedule(roll, a), 120)[i])), "another love, another list");
});

test("the next showpiece is the first one at or after a slot", () => {
  const s = new Schedule(roll, room(8, [1]));
  const p = s.next(10);
  assert.ok(p && p.slot >= 10);
  for (let q = 10; q < p.slot; q++) assert.equal(s.at(q), null);
  assert.equal(new Schedule(roll, room(1, [], [0])).next(0), null);
});

test("a showpiece is timed from the beat it is called on: the cue, two beats of build, then the move", () => {
  const show = new Schedule(roll, room(8, [1])).next(0);
  const t = timed(show, 40, 500);
  assert.equal(t.call, 40);
  assert.equal(t.start, 42);
  assert.ok(t.end - t.start >= 4 && t.end - t.start <= 8, "2 to 4 s at 120 BPM");
  assert.equal(timed(show, 40, 250).end - timed(show, 40, 250).start >= 8, true, "a fast song fits more beats");
  assert.ok(["watch!", "watch this!"].includes(t.cue));
});

test("lovers always dance, the away never, and the rest are inspired at 4%, 12% and 50%", () => {
  for (const mood of ["quiet", "loud", "drop"]) {
    for (let w = 0; w < 200; w++) {
      assert.ok(planFor({ idx: 1, loves: true, away: false }, w, mood, roll).dancing);
      assert.ok(!planFor({ idx: 1, loves: true, away: true }, w, mood, roll).dancing);
      assert.ok(!planFor({ idx: 2, loves: false, away: true }, w, mood, roll).dancing);
    }
    let on = 0;
    const n = 20_000;
    for (let w = 0; w < n; w++) if (planFor({ idx: 2, loves: false, away: false }, w, mood, roll).dancing) on++;
    near(on / n, INSPIRED[mood], 0.01, `inspired in a ${mood} window`);
  }
});

test("a quiet song knows three dances, a loud one five, and excitement needs a drop or a lover in a loud song", () => {
  const kinds = (mood) => new Set(Array.from({ length: 400 }, (_, w) => planFor({ idx: 3, loves: true, away: false }, w, mood, roll).kind));
  assert.deepEqual([...kinds("quiet")].sort(), [...DANCES.slice(0, 3)].sort());
  assert.deepEqual([...kinds("loud")].sort(), [...DANCES].sort());
  const lover = { idx: 1, loves: true, away: false }, other = { idx: 2, loves: false, away: false };
  assert.equal(planFor(lover, 3, "quiet", roll).excited, false);
  assert.equal(planFor(lover, 3, "loud", roll).excited, true);
  assert.equal(planFor(lover, 3, "drop", roll).excited, true);
  for (let w = 0; w < 300; w++) {
    const p = planFor(other, w, "loud", roll);
    assert.equal(p.excited, false, "inspired is not excited, in a loud song");
    const d = planFor(other, w, "drop", roll);
    assert.equal(d.excited, d.dancing, "in a drop, whoever dances is excited");
  }
});

test("a dancer cries on 7% of beats when excited and 0.8% when not, a sitter never does", () => {
  const m = { idx: 4, loves: true, away: false }, n = 60_000;
  const rate = (plan) => { let c = 0; for (let k = 0; k < n; k++) if (cryFor(m, k, plan, roll)) c++; return c / n; };
  near(rate({ dancing: true, kind: "bounce", excited: true }), 0.07, 0.005, "an excited cry");
  near(rate({ dancing: true, kind: "bounce", excited: false }), 0.008, 0.003, "a calm cry");
  assert.equal(rate({ dancing: false, kind: "bounce", excited: false }), 0);
  const words = new Set();
  for (let k = 0; k < n; k++) { const w = cryFor(m, k, { dancing: true, kind: "bounce", excited: true }, roll); if (w) words.add(w); }
  assert.deepEqual([...words].sort(), [...CRIES].sort(), "every cry gets said");
});

test("the crowd cries out at a showpiece's start, a third of the dancers, never the sitters", () => {
  const dancing = { dancing: true, kind: "bounce", excited: false }, n = 20_000;
  let cries = 0;
  for (let s = 0; s < n; s++) {
    const w = crowdCry({ idx: 5, loves: false, away: false }, s, dancing, roll);
    if (w) { cries++; assert.ok(CROWD_CRIES.includes(w)); }
    assert.equal(crowdCry({ idx: 5, loves: false, away: false }, s, { ...dancing, dancing: false }, roll), null);
  }
  near(cries / n, 0.3, 0.012, "the crowd's share");
});

test("a crash makes the one that rushed say bonk and the one it hit say oof, the same on every screen", () => {
  const [a, b] = crashCries(2, 5, 90, roll);
  assert.ok(BONK.includes(a) && OOF.includes(b));
  assert.deepEqual(crashCries(2, 5, 90, makeRoll("party-7f3a|q4#1")), [a, b]);
  const said = new Set(Array.from({ length: 200 }, (_, k) => crashCries(2, 5, k, roll).join()));
  assert.ok(said.size > 3, "the words vary");
});

test("the mood is loud above 0.17, quiet below, and a drop for eight beats after the song drops", () => {
  assert.equal(songMood(0.1, 1e9, 500), "quiet");
  assert.equal(songMood(0.17, 1e9, 500), "quiet");
  assert.equal(songMood(0.18, 1e9, 500), "loud");
  assert.equal(songMood(0.05, 500 * DROP_BEATS - 1, 500), "drop");
  assert.equal(songMood(0.05, 500 * DROP_BEATS, 500), "quiet");
  assert.equal(songMood(0.3, 3000, 250), "loud", "3 s is past eight beats at 240 BPM");
  assert.equal(songMood(0.3, 3000, 500), "drop", "and within eight beats at 120 BPM");
});

test("every dance moves on the beat and stays finite, and only a flip turns the saucer round", () => {
  for (const kind of DANCES)
    for (let bt = 0; bt < 9; bt += 0.05) {
      const P = freshPose();
      dance(P, kind, bt);
      for (const k of ["dx", "dy", "rot", "sx", "sy", "rx", "ry", "rr", "rs"]) assert.ok(Number.isFinite(P[k]), `${kind} ${k} at ${bt}`);
      if (kind !== "flip") assert.equal(P.rot, 0, `${kind} does not turn`);
      assert.ok(P.sy > 0.9 && P.sy <= 1.01, "squash stays small");
    }
  const flip = (bt) => { const P = freshPose(); dance(P, "flip", bt); return P; };
  assert.ok(flip(4.5).rot > 150 && flip(4.5).dy < -20, "a flip turns on every fourth beat");
  assert.equal(flip(5.5).rot, 0);
  const up = freshPose();
  dance(up, "bounce", 0.5);
  assert.ok(up.dy < -8, "a bounce is highest mid-beat");
  const rest = freshPose();
  dance(rest, "shake", 0);
  assert.equal(rest.dx, 0);
});

test("the arms hang in silence, sway in a calm song, and rise and pump in a loud one", () => {
  assert.deepEqual(armsFor(0, 3, 0), [20, 20]);
  const sway = armsFor(0.1, 3.3, 1);
  assert.ok(sway.every((a) => a > 20 && a < 70));
  for (const energy of [0, 0.03, 0.1, 0.2, 0.3, 0.9])
    for (let bt = 0; bt < 40; bt += 0.37)
      for (const seed of [0, 1, 2, 5]) {
        const [l, r] = armsFor(energy, bt, seed);
        assert.ok(Number.isFinite(l) && Number.isFinite(r) && l >= 0 && l <= 180 + 25 && r >= 0 && r <= 180 + 25, `${energy} ${bt} ${seed}: ${l} ${r}`);
      }
  const loud = armsFor(0.3, 9, 1);
  assert.ok(loud[0] > 120 && loud[1] > 120, "raised in a loud song");
});

test("the room's seed is the first member's short id, whatever order the list comes in", () => {
  const m = [{ idx: 3, peerShort: "dddd" }, { idx: 1, peerShort: "bbbb" }, { idx: 2, peerShort: "cccc" }];
  assert.equal(roomSeed(m), "bbbb");
  assert.equal(roomSeed([...m].reverse()), "bbbb");
  assert.equal(roomSeed([]), "");
});

test("a play is named by its entry and which play of it, or by a live share and its song", () => {
  const q = { kind: "queued", entry: 4, play: 1, member: 0, source: 0, song: "" };
  assert.notEqual(playSeed(q), playSeed({ ...q, play: 2 }), "a repeat dances again, differently");
  assert.notEqual(playSeed(q), playSeed({ ...q, entry: 5 }));
  assert.equal(playSeed({ ...q, member: 9 }), playSeed(q), "the sharer does not name a queued play");
  const live = { kind: "live", entry: null, play: 0, member: 2, source: 1, song: "Tone Loop" };
  assert.notEqual(playSeed(live), playSeed({ ...live, song: "Other" }));
  assert.notEqual(playSeed(live), playSeed({ ...live, member: 3 }));
  assert.equal(seedFor("abab", q), `abab|${playSeed(q)}`);
});

test("the beat clock runs at the period until the groove hears a kick, then keeps the groove's phase and never goes back", () => {
  const clock = new BeatClock();
  assert.equal(clock.at(0, null, 500), 0);
  near(clock.at(1000, null, 500), 2, 1e-9, "two beats in a second at 120 BPM");
  near(clock.at(1250, null, 500), 2.5, 1e-9, "and a half");
  // The groove hears its first kick: its count starts at 1 and its phase is 0.3.
  const joined = clock.at(1300, 1.3, 500);
  assert.ok(joined >= 2.6, "never back");
  near(joined % 1, 0.3, 1e-9, "the groove's phase");
  let last = joined;
  for (let t = 1400; t < 4000; t += 100) {
    const bt = clock.at(t, 1.3 + (t - 1300) / 500, 500);
    assert.ok(bt >= last, `the clock goes back at ${t}`);
    last = bt;
  }
  near(last - Math.floor(last), (1.3 + (3900 - 1300) / 500) % 1, 1e-9, "the phase holds");
  // The groove starts over: the clock runs on, then joins the new count the same way.
  const before = last;
  assert.ok(clock.at(4100, null, 500) > before);
  const again = clock.at(4200, 1.1, 500);
  assert.ok(again > before);
  near(again % 1, 0.1, 1e-9);
});
