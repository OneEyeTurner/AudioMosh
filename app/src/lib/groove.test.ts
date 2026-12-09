// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { DROP_COOLDOWN_MS, Groove, QUIET } from "./groove.ts";

/** Seven levels at `t` ms into a song at `bpm`: a kick on every beat over a pad, loud or quiet. */
function levelsAt(t, bpm, loud) {
  const beat = 60000 / bpm;
  const since = (t % beat) / 1000;
  const kick = Math.exp(-since * 18) * (loud ? 1 : 0.55);
  const pad = loud ? 0.55 : 0.12;
  const bands = [kick * 0.9 + pad * 0.2, kick * 0.8 + pad * 0.3, pad, pad * 0.8, pad * 0.6, pad * 0.5, pad * 0.4];
  return bands.map((v) => Math.round(Math.min(1, v) * 255));
}

/** Feeds `ms` of a song from `from` at `rate` messages a second, and returns what each message said. */
function play(g, from, ms, rate, at) {
  const out = [];
  for (let t = from; t < from + ms; t += 1000 / rate) out.push({ t, ...g.feed(at(t), t) });
  return out;
}

test("a 120 BPM kick hits once a beat and sets the period", () => {
  const g = new Groove();
  const heard = play(g, 0, 10_000, 30, (t) => levelsAt(t, 120, true));
  const hits = heard.filter((b) => b.hit).map((b) => b.t);
  // 20 beats in 10 s; the first may land before the detector has a baseline.
  assert.ok(hits.length >= 19 && hits.length <= 20, `${hits.length} hits`);
  for (const t of hits) assert.ok(t % 500 < 70, `a hit at ${t} is ${t % 500} ms after its beat`);
  assert.ok(Math.abs(g.period - 500) < 20, `period ${g.period}`);
  assert.equal(heard.at(-1).count, hits.length);
});

test("the phase runs from 0 at a kick to just under 1, and the beat position never goes back", () => {
  const g = new Groove();
  assert.equal(g.beats(0), null, "no beat before the first kick");
  let last = -1;
  let kick = -1;
  for (let t = 0; t < 6000; t += 1000 / 30) {
    const b = g.feed(levelsAt(t, 120, true), t);
    if (b.hit) {
      assert.equal(g.phase(t), 0);
      kick = t;
    }
    const now = g.beats(t);
    assert.equal(now === null, kick < 0, `a beat position at ${t} only once a kick is heard`);
    if (now === null) continue;
    assert.ok(now >= last, `back from ${last} to ${now} at ${t}`);
    last = now;
    assert.ok(g.phase(t) < 1);
  }
  // Halfway to the next kick, the phase is about a half; a kick that never comes holds it under 1.
  assert.ok(Math.abs(g.phase(kick + 250) - 0.5) < 0.05, `${g.phase(kick + 250)}`);
  assert.ok(g.phase(kick + 5000) < 1);
});

test("quiet then loud drops once, and not again within the cooldown", () => {
  const g = new Groove();
  const quiet = play(g, 0, 4000, 30, (t) => levelsAt(t, 120, false));
  assert.ok(quiet.every((b) => !b.drop));
  assert.ok(quiet.at(-1).energy < QUIET, `quiet energy ${quiet.at(-1).energy}`);
  const loud = play(g, 4000, 3000, 30, (t) => levelsAt(t, 120, true));
  const drops = loud.filter((b) => b.drop);
  assert.equal(drops.length, 1);
  assert.ok(drops[0].t - 4000 < 1000, `the drop came ${drops[0].t - 4000} ms after the loud part`);
  // Quiet again and loud again, all within 8 s of the first drop: no second drop.
  const again = [...play(g, 7000, 2500, 30, (t) => levelsAt(t, 120, false)), ...play(g, 9500, 2000, 30, (t) => levelsAt(t, 120, true))];
  assert.ok(again.every((b) => b.t - drops[0].t < DROP_COOLDOWN_MS));
  assert.equal(again.filter((b) => b.drop).length, 0);
});

test("silence settles: the energy falls away, no kick lands and the beat holds", () => {
  const g = new Groove();
  play(g, 0, 4000, 30, (t) => levelsAt(t, 120, true));
  const count = g.count;
  const silent = play(g, 4000, 5000, 30, () => [0, 0, 0, 0, 0, 0, 0]);
  assert.ok(silent.every((b) => !b.hit && !b.drop));
  assert.ok(g.energy < 0.001, `energy ${g.energy}`);
  assert.equal(g.count, count);
  assert.ok(g.beats(9000) < count + 1);
});

/** The levels an analyzer measures over the `ms` before `t`: the mean of the song over that window. */
function measured(t, ms, at) {
  const steps = Math.max(1, Math.round(ms / 2));
  const sum = Array(7).fill(0);
  for (let i = 0; i < steps; i++) at(t - (i * ms) / steps).forEach((l, b) => (sum[b] += l));
  return sum.map((s) => Math.round(s / steps));
}

test("the mood is the same whether levels come 8, 30 or 144 times a second", () => {
  const song = (t) => levelsAt(t, 120, t >= 3000);
  const runs = [8, 30, 144].map((rate) => {
    const g = new Groove();
    const heard = play(g, 0, 6000, rate, (t) => measured(t, 1000 / rate, song));
    const energyAt = (ms) => heard.findLast((b) => b.t <= ms).energy;
    return { energy: [1000, 2900, 4000, 5900].map(energyAt), drop: heard.find((b) => b.drop)?.t };
  });
  for (const r of runs.slice(1)) {
    r.energy.forEach((e, i) => assert.ok(Math.abs(e - runs[0].energy[i]) < 0.03, `${e} against ${runs[0].energy[i]}`));
    assert.ok(r.drop !== undefined && Math.abs(r.drop - runs[0].drop) < 300, `drop at ${r.drop} against ${runs[0].drop}`);
  }
});
