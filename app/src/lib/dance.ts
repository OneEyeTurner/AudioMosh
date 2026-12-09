// Who dances, what they cry, which swarm pattern the room flies and which showpiece plays when.
// Nothing here travels. Every app works the same answer out from what every app already holds:
// the room's seed, the play on stage, each member's index and whether they love the song, and the
// song's shared position cut into slots. `roll` (roll.ts) turns those into the same number from 0
// to 1 on every screen. What an app measures for itself, the mood and the beat, only times a dance
// or tilts its odds; it never seeds a showpiece. This module has no Svelte or Tauri imports and no
// clock: positions and times are arguments. `node --test` runs `dance.test.ts`.
import { CALM_OF, PATTERNS, type Mood, type Pattern } from "./flight.ts";
import { MOVES, RARITIES, RARITY, beatsFor, type Move } from "./moves.ts";
import { ease, type Arms, type Pose } from "./pose.ts";
import type { Roll } from "./roll.ts";

/** A showpiece slot: the shared song position cut into fixed 4 s slots, which every app agrees on. The app has no tempo to cut it into bars. */
export const SLOT_MS = 4000;
/** A swarm section: the pattern is rolled again every 16 s of song. */
export const SECTION_MS = 16000;
/** A performer, or the second saucer of a move, rests this long before it may perform again. */
export const PERFORMER_COOL_S = 20;
/** The beat the rolls of a rush read: the song's position on a fixed 500 ms grid, the same on every screen whatever the tempo. */
export const KEY_MS = 500;

/** What the schedule and the plans read of a member. */
export interface Dancer {
  idx: number;
  loves: boolean;
  away: boolean;
}

/** The slot of a song position. */
export const slotAt = (posMs: number): number => Math.max(0, Math.floor(posMs / SLOT_MS));
/** The swarm section of a song position. */
export const sectionAt = (posMs: number): number => Math.max(0, Math.floor(posMs / SECTION_MS));
/** The beat key of a song position: it names the same beat on every screen, for rolls. */
export const beatKey = (posMs: number): number => Math.max(0, Math.floor(posMs / KEY_MS));

/**
 * This app's beat position, which only grows. The groove counts the kicks it hears and knows no
 * beat before the first, so until then the clock runs at the beat period, and it joins the
 * groove's count a whole number of beats ahead, so the phase stays the groove's and the position
 * never goes back. A groove that starts over, when the page stops hearing the stage, is joined the same way.
 */
export class BeatClock {
  #bt = 0;
  #at: number | null = null;
  #offset: number | null = null;

  /** The beat position at `now`, given the groove's `beats(now)` (null before its first kick) and its period in ms. */
  at(now: number, grooveBeats: number | null, periodMs: number): number {
    const dt = this.#at === null ? 0 : Math.max(0, now - this.#at);
    this.#at = now;
    if (grooveBeats === null) {
      this.#offset = null;
      this.#bt += dt / periodMs;
      return this.#bt;
    }
    this.#offset ??= Math.max(0, Math.ceil(this.#bt - grooveBeats));
    this.#bt = Math.max(this.#bt, grooveBeats + this.#offset);
    return this.#bt;
  }
}

/*
 * The mood. Each app measures it from the stage levels it hears, so a bar right on a threshold may
 * read loud on one screen and quiet on another: only an inspired dance, a cry, a rush or that
 * section's swarm pattern depend on it. Showpieces do not.
 */

/** Past this energy the song is loud. */
export const LOUD_ENERGY = 0.17;
/** The drop is the mood for this many beats after the song drops. */
export const DROP_BEATS = 8;

/** The mood from the groove's energy and the time since its last drop. */
export const songMood = (energy: number, sinceDropMs: number, beatMs: number): Mood =>
  sinceDropMs < beatMs * DROP_BEATS ? "drop" : energy > LOUD_ENERGY ? "loud" : "quiet";

/*
 * Dancing.
 */

export const DANCES = ["bounce", "nod", "shake", "spin", "flip"] as const;
export type DanceKind = (typeof DANCES)[number];
export const CRIES: readonly string[] = ["ooo", "ahh", "woo!", "wheee", "yesss", "whoa", "eep!", "zorp!"];
/** The cries the crowd lets out when a showpiece starts. */
export const CROWD_CRIES: readonly string[] = ["ooo", "ahh", "whoa"];
export const BONK: readonly string[] = ["bonk!", "zorp!", "wheee"];
export const OOF: readonly string[] = ["oof", "hey!", "eep!"];
/** The chance a member who does not love the song dances anyway in a window, by mood. */
export const INSPIRED: Readonly<Record<Mood, number>> = { quiet: 0.04, loud: 0.12, drop: 0.5 };
/** The share of the crowd that cries out at a showpiece's start. */
export const CROWD_SHARE = 0.3;
/** The chance of a cry on a beat while dancing, excited or not. */
export const CRY_ODDS = { excited: 0.07, calm: 0.008 } as const;

export interface Plan {
  dancing: boolean;
  kind: DanceKind;
  excited: boolean;
}
/** The plan of a member who does not dance. */
export const IDLE_PLAN: Plan = { dancing: false, kind: "bounce", excited: false };

/** One slot at a time: does this member dance, which dance, and how excited are they. A quiet song
 * knows only the first three dances. */
export function planFor(m: Dancer, window: number, mood: Mood, roll: Roll): Plan {
  const dancing = !m.away && (m.loves || roll(m.idx, "inspired", window) < INSPIRED[mood]);
  const kind = DANCES[Math.floor(roll(m.idx, "dance", window) * (mood === "quiet" ? 3 : DANCES.length))];
  return { dancing, kind, excited: dancing && (mood === "drop" || (m.loves && mood === "loud")) };
}

/** A short cry on this beat, or none: often when excited, now and then while dancing. */
export function cryFor(m: Dancer, key: number, plan: Plan, roll: Roll): string | null {
  if (!plan.dancing || roll(m.idx, "cry", key) >= (plan.excited ? CRY_ODDS.excited : CRY_ODDS.calm)) return null;
  return CRIES[Math.floor(roll(m.idx, "word", key) * CRIES.length)];
}

/** The crowd's cry at a showpiece's start: some of the dancers, not the performers. */
export function crowdCry(m: Dancer, slot: number, plan: Plan, roll: Roll): string | null {
  if (!plan.dancing || roll("crowd", slot, m.idx) >= CROWD_SHARE) return null;
  return CROWD_CRIES[Math.floor(roll("crowd-word", slot, m.idx) * CROWD_CRIES.length)];
}

/** What the two saucers of a crash say: the one that rushed, then the one it hit. */
export const crashCries = (rusher: number, hit: number, key: number, roll: Roll): [string, string] => [
  BONK[Math.floor(roll(rusher, "bonk", key) * BONK.length)],
  OOF[Math.floor(roll(hit, "oof", key) * OOF.length)],
];

/** One dance on the beat. `bt` is the song's beat with its fraction. */
export function dance(P: Pose, kind: DanceKind, bt: number): void {
  const n = Math.floor(bt), p = bt - n, up = Math.sin(Math.PI * p), land = Math.max(0, 1 - p * 5);
  if (kind === "bounce") { P.dy -= up * 9; P.sy = 1 - 0.08 * land; P.sx = 1 + 0.06 * land; }
  else if (kind === "nod") { P.ry = up * 4; P.rr = (n % 2 ? 7 : -7) * up; P.dy -= up * 2; }
  else if (kind === "shake") { P.dx = Math.sin(p * Math.PI * 4) * 4; P.rr = Math.sin(p * Math.PI * 4) * 9; }
  else if (kind === "spin") { P.sx = Math.cos(ease(((n % 2) + p) / 2) * Math.PI * 2); P.dy -= up * 4; }
  else if (n % 4 === 0) { P.rot = ease(p) * 360; P.dy -= up * 22; }
  else P.dy -= up * 6;
}

/** Calmer songs sway; louder ones wave, pump and raise. Arm angles in degrees: 0 hangs, 180 points up. */
export function armsFor(energy: number, bt: number, seed: number): Arms {
  const n = Math.floor(bt), kickNow = Math.max(0, 1 - (bt - n) * 1.6), s = Math.sin(bt * 1.2 + seed);
  if (energy < 0.04) return [20, 20];
  if (energy < 0.15) return [45 + s * 18, 45 - s * 18];
  if (energy < 0.23)
    return (Math.floor(n / 4) + seed) % 2 ? [40 + kickNow * 10, 140 + Math.sin(bt * 9) * 25] : [70 + kickNow * 90, 70 + kickNow * 90];
  return (Math.floor(n / 8) + seed) % 3 === 0 ? [70 + kickNow * 90, 70 + kickNow * 90] : [150 + s * 12 + kickNow * 10, 150 - s * 12 + kickNow * 10];
}

/*
 * The swarm pattern.
 */

/** One of `list`, picked by `weight` from `r`, a number from 0 to 1. */
export function weighted<T>(list: readonly T[], weight: (x: T) => number, r: number): T {
  let at = r * list.reduce((s, x) => s + weight(x), 0);
  for (const x of list) if ((at -= weight(x)) < 0) return x;
  return list[list.length - 1];
}

/** The odds of each pattern in a section of this mood, given the share of members who love the song. */
export const patternOdds = (mood: Mood, love: number): { pattern: Pattern; odds: number }[] => {
  const all = PATTERNS.map((pattern) => ({ pattern, odds: pattern.odds(CALM_OF[mood], love) }));
  const sum = all.reduce((s, p) => s + p.odds, 0);
  return all.map((p) => ({ ...p, odds: p.odds / sum }));
};

/** The pattern for a section: the same on every screen from the section, the mood and how many love the song. */
export const patternFor = (section: number, mood: Mood, love: number, roll: Roll): Pattern =>
  weighted(PATTERNS, (p) => p.odds(CALM_OF[mood], love), roll("pattern", section));

/*
 * The showpiece schedule.
 */

/** A showpiece the schedule picked for a slot. `crew` is the second saucer of a move that takes two. */
export interface Show {
  slot: number;
  who: number;
  crew: number | null;
  move: Move;
  cue: string;
}

/** A showpiece with its place on this app's beat count: the cue on `call`, the move from `start` to `end`. */
export interface Timed extends Show {
  call: number;
  start: number;
  end: number;
}

/** A showpiece timed from the beat `call`: the cue, two beats of build, then the move, as long as the tempo lets it run. */
export const timed = (show: Show, call: number, beatMs: number): Timed => ({ ...show, call, start: call + 2, end: call + 2 + beatsFor(show.move, beatMs) });

/**
 * The showpiece of slot `s`, or none. Slots are worked out in order from the song's start, so a
 * cooldown counts the moves that really played, and a friend who joins late gets the same list.
 * Lovers are three times as likely to perform as anyone else. The rarity comes first, then one of
 * its moves that is not resting, so each rarity plays as often as `RARITY` says.
 */
export function pickSlot(s: number, members: readonly Dancer[], done: readonly (Show | null)[], roll: Roll): Show | null {
  const pool = members.filter((m) => !m.away);
  if (!pool.length || roll("show", s) >= (pool.some((m) => m.loves) ? 0.4 : 0.15)) return null;
  const slotS = SLOT_MS / 1000, recent: { o: Show; gap: number }[] = [];
  for (let q = s - 1; q >= 0 && (s - q) * slotS < RARITY.legendary.coolS; q--) {
    const o = done[q];
    if (o) recent.push({ o, gap: (s - q) * slotS });
  }
  const busy = new Set(recent.filter((r) => r.gap < PERFORMER_COOL_S).flatMap((r) => [r.o.who, r.o.crew]));
  const free = pool.filter((m) => !busy.has(m.idx));
  const rarity = weighted(RARITIES, (r) => RARITY[r].odds, roll("rarity", s));
  const moves = MOVES.filter((mv) => mv.rarity === rarity && (!mv.crew || free.length > 1) && !recent.some((r) => r.o.move === mv && r.gap < RARITY[mv.rarity].coolS));
  if (!free.length || !moves.length) return null;
  const who = weighted(free, (m) => (m.loves ? 3 : 1), roll("who", s));
  const move = moves[Math.floor(roll("move", s) * moves.length)];
  const rest = free.filter((m) => m !== who), crew = move.crew ? rest[Math.floor(roll("crew", s) * rest.length)].idx : null;
  return { slot: s, who: who.idx, crew, move, cue: roll("cue", s) < 0.5 ? "watch!" : "watch this!" };
}

/** The schedule of one play: its picks, worked out in order from slot 0 the first time each is asked for. */
export class Schedule {
  readonly #picks: (Show | null)[] = [];
  readonly roll: Roll;
  readonly members: readonly Dancer[];

  constructor(roll: Roll, members: readonly Dancer[]) {
    this.roll = roll;
    this.members = members;
  }

  at(slot: number): Show | null {
    for (let q = this.#picks.length; q <= slot; q++) this.#picks.push(pickSlot(q, this.members, this.#picks, this.roll));
    return this.#picks[slot] ?? null;
  }

  /** The first showpiece from slot `from` on, within `within` slots. */
  next(from: number, within = 40): Show | null {
    for (let s = Math.max(0, from); s < from + within; s++) {
      const p = this.at(s);
      if (p) return p;
    }
    return null;
  }
}

/*
 * What the rolls read.
 */

/** What changes the schedule: the room's seed, the play, and who is here and who loves the song. A change reshapes the schedule the same way on every screen. */
export const scheduleKey = (seed: string, members: readonly Dancer[]): string =>
  [seed, ...members.map((m) => `${m.idx}${m.loves ? "+" : "-"}${m.away ? "a" : "h"}`)].join("|");

/** The room's seed: what every app holds that names the room. The room's id is not in the view, so
 * it is the first member's, the lowest index's, short id, which every screen lists and which stays
 * while the room lives. */
export function roomSeed(members: readonly { idx: number; peerShort: string }[]): string {
  let first: { idx: number; peerShort: string } | undefined;
  for (const m of members) if (!first || m.idx < first.idx) first = m;
  return first?.peerShort ?? "";
}

/** What names the play on stage, the same on every screen: a queued entry and which play of it,
 * or a live share's key and its song. A repeat of a track is a new play, so it dances again, differently. */
export interface PlayRef {
  kind: "live" | "queued";
  entry: number | null;
  play: number;
  member: number;
  source: number;
  song: string;
}

export const playSeed = (p: PlayRef): string =>
  p.kind === "queued" ? `q${p.entry ?? ""}#${p.play}` : `l${p.member}.${p.source}|${p.song}`;

/** The seed one play rolls from. */
export const seedFor = (room: string, p: PlayRef): string => `${room}|${playSeed(p)}`;
