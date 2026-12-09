// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { THEMES, tokens } from "./css.test-util.ts";
import { contrast, rgb } from "./appearance.ts";
import {
  DEFAULT_TEMPERAMENT, FEELINGS, FEELING_NAMES, FINISHES, GUESS_HELP, PRESETS, SWAY, TINT_COLORS, TRAITS,
  finishLabel, guess, randomTemperament, safeFeeling, safeStep, sameTemperament, shareBar, summary, swayOf,
  tintSummary, titleOf, wonOver,
} from "./feelings.ts";

const RUST = readFileSync(new URL("../../../crates/mosh-core/src/chatter.rs", import.meta.url), "utf8");

test("the feelings are mosh-core's, in order, with plain first when the Rust side has it", () => {
  const body = RUST.match(/pub enum Feeling \{([\s\S]*?)\n\}/)[1];
  const rust = [...body.matchAll(/^\s*([A-Z][A-Za-z]*)(?:\s*=\s*\d+)?,/gm)].map((m) => m[1][0].toLowerCase() + m[1].slice(1));
  assert.ok(rust.length >= 6, "found the enum");
  const mine = rust.includes("plain") ? FEELING_NAMES : FEELING_NAMES.filter((n) => n !== "plain");
  assert.deepEqual(mine, rust);
  assert.equal(FEELING_NAMES[0], "plain");
  assert.equal(new Set(FEELINGS.map((f) => f.label)).size, FEELINGS.length);
  for (const f of FEELINGS) assert.equal(f.glyph === "", f.name === "plain", `${f.name} has a badge unless plain`);
});

test("an unknown feeling or step reads as the default", () => {
  assert.equal(safeFeeling("smug"), "smug");
  assert.equal(safeFeeling("shocked"), "plain");
  assert.equal(safeFeeling(undefined), "plain");
  assert.equal(safeStep(4), 4);
  assert.equal(safeStep(5), 2);
  assert.equal(safeStep("3"), 2);
});

test("typed words guess their feeling from punctuation, capitals, emoji and a few words", () => {
  const cases = {
    "who's next?": "plain",
    "": "plain",
    "this is a BANGER": "excited",
    "let's go!!": "excited",
    "WOW": "plain",
    "NICE one": "excited",
    "🔥": "excited",
    "mm, nice vibes…": "chill",
    "so chill": "chill",
    "wait...": "chill",
    "called it 😏": "smug",
    "obviously": "smug",
    "huh??": "confused",
    "what?!": "confused",
    "idk man": "confused",
    "love this ❤": "wholesome",
    "thanks friend": "wholesome",
    "<3": "wholesome",
    "uwu": "weird",
    "this song is cursed": "weird",
    "🌀": "weird",
  };
  for (const [text, feeling] of Object.entries(cases)) assert.equal(guess(text), feeling, text);
  // A heart outranks the rest, and every guess is a feeling the menu lists.
  assert.equal(guess("LOVE this!!"), "wholesome");
  for (const text of Object.keys(cases)) assert.ok(FEELING_NAMES.includes(guess(text)));
  assert.match(GUESS_HELP, /Plain\.$/);
});

test("the middle step of every trait is today's behavior, in the default temperament", () => {
  assert.deepEqual(DEFAULT_TEMPERAMENT, { chatty: 2, excitable: 2, easy: 2, party: 2, sass: 2 });
  assert.equal(titleOf(DEFAULT_TEMPERAMENT), "An even-tempered alien");
  assert.equal(swayOf(2), 1);
  assert.deepEqual(TRAITS.map((t) => t.key), ["chatty", "excitable", "easy", "party", "sass"]);
  assert.deepEqual(TRAITS.map((t) => t.steps), [
    ["Silent", "Shy", "Rare", "Chatty", "Lively"],
    ["Mellow", "Calm", "Even", "Perky", "Hyper"],
    ["Picky", "Choosy", "Open", "Easy", "Loves everything"],
    ["Wallflower", "Swayer", "Groover", "Dancer", "Party animal"],
    ["Sweet", "Kind", "Even", "Cheeky", "Sassy"],
  ]);
  for (const t of TRAITS) {
    const said = [0, 1, 2, 3, 4].map((s) => t.at(s));
    assert.equal(new Set(said).size, 5, `${t.key}: each step says something of its own`);
    for (const s of said) assert.ok(s.endsWith("."), `${t.key}: ${s}`);
  }
});

test("each step says the numbers the Rust side uses", () => {
  const chatty = TRAITS[0];
  assert.match(chatty.at(2), /30% of new songs and 12% of other cues, at most once in 5 min\. Answers 20%/);
  assert.match(chatty.at(4), /60% of new songs and 30% of other cues, at most once in 2 min\. Answers 45%/);
  assert.match(chatty.at(1), /15% .* 6% .* once in 8 min\. Answers 10%/);
  assert.match(chatty.at(3), /45% .* 20% .* once in 3 min\. Answers 32%/);
  assert.match(chatty.at(0), /Never speaks/);
  assert.match(TRAITS[1].at(4), /Excited lines ×4, chill lines ×0\.25/);
  assert.match(TRAITS[1].at(0), /Excited lines ×0\.25, chill lines ×4/);
  assert.match(TRAITS[4].at(3), /Smug and weird lines ×2, wholesome lines ×0\.5/);
  assert.match(TRAITS[4].at(0), /Smug and weird lines ×0\.25, wholesome lines ×4/);
});

test("Party scales the sway up with each step, and the middle step is today's", () => {
  assert.equal(SWAY.length, 5);
  for (let i = 1; i < SWAY.length; i++) assert.ok(SWAY[i] > SWAY[i - 1]);
  assert.equal(SWAY[2], 1);
  assert.ok(SWAY[0] > 0, "even a wallflower sways a little");
});

test("the room wins an alien over by its Easy to win step", () => {
  // Picky: never.
  for (const [loving, others] of [[1, 1], [3, 3], [15, 15]]) assert.equal(wonOver(0, loving, others), false);
  // Choosy: every other member, and at least two of them.
  assert.equal(wonOver(1, 1, 1), false, "one other member is not a room");
  assert.equal(wonOver(1, 2, 2), true);
  assert.equal(wonOver(1, 2, 3), false);
  assert.equal(wonOver(1, 5, 5), true);
  // Open: two in three.
  assert.equal(wonOver(2, 2, 3), true);
  assert.equal(wonOver(2, 1, 3), false);
  assert.equal(wonOver(2, 1, 1), true);
  assert.equal(wonOver(2, 4, 6), true);
  assert.equal(wonOver(2, 3, 6), false);
  // Easy: half.
  assert.equal(wonOver(3, 1, 2), true);
  assert.equal(wonOver(3, 1, 3), false);
  assert.equal(wonOver(3, 3, 6), true);
  // Loves everything: any one.
  assert.equal(wonOver(4, 1, 15), true);
  // Nobody loving, or nobody else in the room, never wins it over.
  for (const easy of [0, 1, 2, 3, 4]) {
    assert.equal(wonOver(easy, 0, 5), false, `step ${easy}, nobody loves it`);
    assert.equal(wonOver(easy, 0, 0), false, `step ${easy}, alone`);
  }
  // A lower step never wins when a higher one does not.
  for (let others = 1; others <= 15; others++) {
    for (let loving = 0; loving <= others; loving++) {
      for (let easy = 1; easy <= 4; easy++) {
        if (wonOver(easy - 1, loving, others)) assert.ok(wonOver(easy, loving, others), `${easy} ${loving}/${others}`);
      }
    }
  }
});

test("the presets are the signed-off five, each of five valid steps", () => {
  assert.deepEqual(PRESETS.map((p) => [p.id, p.label]), [["even", "Even"], ["chill", "Chill"], ["hype", "Hype"], ["diva", "Diva"], ["shy", "Shy"]]);
  const row = (id) => Object.values(PRESETS.find((p) => p.id === id).steps);
  assert.deepEqual(row("even"), [2, 2, 2, 2, 2]);
  assert.deepEqual(row("chill"), [1, 0, 3, 1, 1]);
  assert.deepEqual(row("hype"), [4, 4, 4, 4, 2]);
  assert.deepEqual(row("diva"), [3, 3, 0, 3, 4]);
  assert.deepEqual(row("shy"), [0, 1, 2, 0, 1]);
  assert.ok(sameTemperament(PRESETS[0].steps, DEFAULT_TEMPERAMENT));
  assert.ok(!sameTemperament(PRESETS[1].steps, DEFAULT_TEMPERAMENT));
});

test("a random temperament draws five steps, the ends included", () => {
  assert.deepEqual(Object.values(randomTemperament(() => 0)), [0, 0, 0, 0, 0]);
  assert.deepEqual(Object.values(randomTemperament(() => 0.999999)), [4, 4, 4, 4, 4]);
  assert.deepEqual(Object.values(randomTemperament(() => 1)), [4, 4, 4, 4, 4], "never past the last step");
});

test("a title sums a temperament up", () => {
  assert.equal(titleOf({ chatty: 3, excitable: 3, easy: 2, party: 4, sass: 3 }), "A chatty party animal");
  assert.equal(titleOf({ chatty: 1, excitable: 0, easy: 2, party: 2, sass: 2 }), "A quiet drifter");
  assert.equal(titleOf({ chatty: 0, excitable: 2, easy: 2, party: 2, sass: 2 }), "A quiet one");
  assert.equal(titleOf({ chatty: 2, excitable: 2, easy: 2, party: 2, sass: 4 }), "A diva");
  assert.equal(titleOf({ chatty: 4, excitable: 2, easy: 2, party: 2, sass: 2 }), "A chatterbox");
  assert.equal(titleOf({ chatty: 2, excitable: 2, easy: 4, party: 2, sass: 2 }), "A superfan");
  assert.equal(titleOf({ chatty: 2, excitable: 2, easy: 0, party: 2, sass: 2 }), "A critic");
  // An adjective takes "An" before a vowel.
  assert.equal(titleOf({ chatty: 2, excitable: 2, easy: 4, party: 0, sass: 2 }), "A starry-eyed wallflower");
  for (const p of PRESETS) assert.match(titleOf(p.steps), /^An? /);
  // Every temperament has a title.
  for (let a = 0; a < 5; a++) for (let b = 0; b < 5; b++) assert.match(titleOf({ chatty: a, excitable: b, easy: a, party: b, sass: a }), /^An? \S/);
});

test("the summary names each step, in the traits' order", () => {
  assert.equal(summary(DEFAULT_TEMPERAMENT), "Rare · Even · Open · Groover · Even");
  assert.equal(summary({ chatty: 4, excitable: 0, easy: 4, party: 0, sass: 4 }), "Lively · Mellow · Loves everything · Wallflower · Sassy");
});

test("the share bar keeps what shows, in menu order, adding up to one", () => {
  const bar = shareBar({ smug: 0.3, excited: 0.6, chill: 0.1, weird: 0.001 });
  assert.deepEqual(bar.map((b) => b.feeling), ["excited", "chill", "smug"]);
  assert.ok(Math.abs(bar.reduce((a, b) => a + b.share, 0) - 1) < 1e-9);
  assert.deepEqual(shareBar({}), []);
  assert.deepEqual(shareBar({ plain: -1, smug: 0 }), []);
});

test("the tint choices are the contract's", () => {
  assert.deepEqual(FINISHES.map((f) => f.value), ["none", "outline", "glow", "shine"]);
  assert.deepEqual(TINT_COLORS.map((c) => c.value), ["alien", "lemon", "cyan", "pink", "lime", "white", "rainbow"]);
  assert.equal(finishLabel("shine"), "Shine");
  assert.equal(tintSummary({ finish: "none", color: "pink" }), "No bubble tint.");
  assert.equal(tintSummary({ finish: "outline", color: "lemon" }), "Bubble tint: Outline, lemon.");
});

// The feeling colors and the Shine sheen, as app.css gives each theme.
const mix = (a, b, p) => a.map((v, i) => Math.round(v * p + b[i] * (1 - p)));

test("every feeling has a color in both themes, the badge reads at 3:1 and the words at 4.5:1 under a Shine", () => {
  const RAINBOW_SHEEN = ["#fca5a5", "#fde68a", "#86efac", "#93c5fd"];
  for (const theme of THEMES) {
    const t = tokens(theme, "violet");
    const surface = rgb(t["--surface"]);
    const words = rgb(t["--text"]);
    for (const f of FEELINGS.filter((f) => f.name !== "plain")) {
      const color = t[`--f-${f.name}`];
      assert.ok(color, `${theme} --f-${f.name}`);
      assert.ok(contrast(rgb(color), surface) >= 3, `${theme} ${f.name} badge ${contrast(rgb(color), surface).toFixed(2)}`);
    }
    assert.ok(contrast(rgb(t["--muted"]), surface) >= 3, `${theme} the plain border`);
    // The brightest the sheen gets: a tint color mixed toward white, at the sheen's opacity.
    const alpha = Number(t["--sheen-a"]);
    const toward = Number.parseFloat(t["--sheen-tint"]) / 100;
    const sheens = [...["lemon", "cyan", "pink", "lime", "white"].map((c) => mix(rgb(t[`--t-${c}`]), [255, 255, 255], toward)), ...RAINBOW_SHEEN.map((c) => rgb(c))];
    for (const sheen of sheens) {
      const under = mix(sheen, surface, alpha);
      assert.ok(contrast(words, under) >= 4.5, `${theme} words under a ${sheen} sheen ${contrast(words, under).toFixed(2)}`);
    }
    // The rainbow tint has its six colors, then the first again for the conic gradient.
    const stops = t["--t-rainbow"].split(",").map((s) => s.trim());
    assert.equal(stops.length, 7);
    assert.equal(stops[0], stops[6]);
    // The alien's own tint is drawn from its skin, so it has no variable of its own here.
    assert.ok(t["--t-rainbow-mid"]);
  }
});

test("the words on a chosen or hovered feeling row keep 4.5:1, in both themes", () => {
  for (const theme of THEMES) {
    const t = tokens(theme, "violet");
    const surface = rgb(t["--surface"]);
    const hues = [...FEELINGS.filter((f) => f.name !== "plain").map((f) => t[`--f-${f.name}`]), t["--muted"], t["--accent"]];
    for (const hue of hues) {
      // `.pick` in app.css: 14% of the row's color over --surface when chosen, 8% on hover.
      for (const share of [0.14, 0.08]) {
        const box = mix(rgb(hue), surface, share);
        assert.ok(contrast(rgb(t["--text"]), box) >= 4.5, `${theme} ${hue} at ${share}`);
      }
      assert.ok(contrast(rgb(hue), surface) >= 3, `${theme} the chosen row's border ${hue}`);
    }
  }
  assert.match(readFileSync(new URL("../app.css", import.meta.url), "utf8"), /color-mix\(in srgb, var\(--box\) 14%, var\(--surface\)\)/);
});
