// Run with `npm test` (node --test). Node strips the types, so this file uses no TypeScript-only
// syntax and imports with the .ts extension. The app's tsconfig leaves it out. The Rust side
// parses the file and has the last word on every field: `app/src-tauri/src/settings.rs`.
import { test } from "node:test";
import assert from "node:assert/strict";
import { DEFAULT_SETTINGS, MAX_TURN_SEC, MIN_TURN_SEC, accentChoice, accentPatch, hostIntent, migrate, plausibleName, turnSec } from "./settings.ts";
import { DEFAULT_AVATAR } from "./avatar.ts";
import { encode, fromOld } from "./look.ts";

const ch = (...cps) => String.fromCodePoint(...cps);

test("a plausible name has 1 to 32 characters and nothing that breaks text", () => {
  assert.ok(plausibleName("Ada"));
  assert.ok(plausibleName("  Ada  "));
  assert.ok(plausibleName("x".repeat(32)));
  assert.ok(plausibleName(ch(0x1f3b5).repeat(32)), "32 emoji are 32 characters");
  assert.ok(plausibleName("Zoë 李"));
  assert.ok(!plausibleName(""));
  assert.ok(!plausibleName("   "));
  assert.ok(!plausibleName("x".repeat(33)));
  // Only invisible characters: zero-width space, word joiner, variation selector, with spaces.
  assert.ok(!plausibleName(ch(0x200b, 0x2060)));
  assert.ok(!plausibleName(`${ch(0x200b)} ${ch(0xfe0f)}`));
  assert.ok(plausibleName(`${ch(0x2764, 0xfe0f)}`), "an emoji with a variation selector");
  for (const cp of [0x0, 0x7, 0x1b, 0x7f, 0x85, 0x61c, 0x200e, 0x200f, 0x2028, 0x2029, 0x202a, 0x202e, 0x2066, 0x2069, 0xfff9, 0xfffb]) {
    assert.ok(!plausibleName(`a${ch(cp)}b`), `U+${cp.toString(16)}`);
  }
});

test("migrate moves the old name and output into fields still at their default", () => {
  assert.deepEqual(migrate(DEFAULT_SETTINGS, { name: " Ada ", output: "Speakers" }), { name: "Ada", output: "Speakers" });
  assert.deepEqual(migrate(DEFAULT_SETTINGS, { name: "Ada", output: null }), { name: "Ada" });
  assert.equal(migrate(DEFAULT_SETTINGS, { name: null, output: null }), null);
  // Settings already chosen win.
  const chosen = { ...DEFAULT_SETTINGS, name: "Bea", output: "Headphones" };
  assert.equal(migrate(chosen, { name: "Ada", output: "Speakers" }), null);
  // A name that could not pass stays behind.
  assert.equal(migrate(DEFAULT_SETTINGS, { name: `a${ch(0x202e)}b`, output: null }), null);
  assert.equal(migrate(DEFAULT_SETTINGS, { name: "   ", output: null }), null);
});

test("Album art and the four colors are one choice, saved in two fields", () => {
  assert.equal(accentChoice(DEFAULT_SETTINGS), "album");
  assert.equal(accentChoice({ ...DEFAULT_SETTINGS, accent: "rose" }), "album");
  assert.equal(accentChoice({ ...DEFAULT_SETTINGS, albumAccent: false, accent: "teal" }), "teal");
  assert.deepEqual(accentPatch("album"), { albumAccent: true });
  assert.deepEqual(accentPatch("rose"), { albumAccent: false, accent: "rose" });
  // Picking violet turns Album art off, though violet is also what Album art shows with no cover.
  assert.equal(accentChoice({ ...DEFAULT_SETTINGS, ...accentPatch("violet") }), "violet");
});

test("the host intent puts a new room in the default mode", () => {
  assert.equal(hostIntent(DEFAULT_SETTINGS), null, "a new room is already open");
  assert.deepEqual(hostIntent({ ...DEFAULT_SETTINGS, hostMode: "queue" }), { kind: "setMode", mode: "queue" });
  assert.deepEqual(hostIntent({ ...DEFAULT_SETTINGS, hostMode: "elected" }), { kind: "setMode", mode: "elected" });
  assert.deepEqual(hostIntent({ ...DEFAULT_SETTINGS, hostMode: "roundRobin", turnSec: 90 }), { kind: "setMode", mode: "roundRobin", turnMs: 90_000 });
});

test("a turn length is a whole number of seconds in range", () => {
  assert.equal(turnSec(MIN_TURN_SEC), MIN_TURN_SEC);
  assert.equal(turnSec(MAX_TURN_SEC), MAX_TURN_SEC);
  assert.equal(turnSec(60), 60);
  for (const bad of [null, MIN_TURN_SEC - 1, MAX_TURN_SEC + 1, 60.5, NaN, Infinity, -60]) assert.equal(turnSec(bad), null, String(bad));
});

test("the defaults match the Rust defaults", () => {
  assert.deepEqual(DEFAULT_SETTINGS, {
    name: "",
    output: null,
    volume: 100,
    hostMode: "open",
    turnSec: 60,
    rememberShare: true,
    lastApps: [],
    theme: "system",
    accent: "violet",
    albumAccent: true,
    motion: "system",
    textSize: "normal",
    stageBars: "bars",
    stageVisual: "haloRibbons",
    discordPresence: false,
    discordJoin: false,
    // `Settings::default()`. A first run and a reset draw a random alien instead.
    avatar: DEFAULT_AVATAR,
    saucer: null,
    stageMark: "ring",
    othersMarks: "theirs",
    look: encode(fromOld(DEFAULT_AVATAR)),
    savedLooks: [null, null, null],
    updateChannel: "stable",
    keepDownloads: false,
    libraryCapGb: null,
    chatter: "rare",
    temperament: { chatty: 2, excitable: 2, easy: 2, party: 2, sass: 2 },
    bubbleTint: { finish: "none", color: "alien" },
    bubbles: true,
    roomControl: false,
    discordShareReminder: true,
    menuPresence: true,
    laserType: 0,
    laserImpact: 0,
    stageLevel: 100,
  });
});
