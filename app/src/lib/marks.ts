// The on-stage marks as data: the 15 marks a member can wear while on stage, in the order
// `mosh_core::mark::StageMark` numbers them (`marks.test.ts` reads it), which one the room shows
// for a member, and the beat values the moving marks read. `markArt.ts` draws them and
// `StageMark.svelte` puts them on an alien. This module has no Svelte or Tauri imports, so
// `node --test` runs `marks.test.ts`.

/** Every mark, in `mosh-core`'s order. A mark the app does not know shows as the ring. */
export const MARK_IDS = [
  "ring", "star", "eq", "pulse", "beam", "moon", "signal", "stars", "nebula", "plasma", "dust", "partyHat", "shades", "cowFan", "stache",
] as const;
export type MarkId = (typeof MARK_IDS)[number];
export const DEFAULT_MARK: MarkId = "ring";

export type MarkGroup = "practical" | "thematic" | "aura" | "silly";
/** `body` marks sit around the whole alien, `head` marks on its head. */
export type Anchor = "body" | "head";
/** `still` never moves, `moves` plays once as the turn starts, `beat` follows the beat and
 * `energy` how loud the song is. */
export type MarkKind = "still" | "moves" | "beat" | "energy";

export interface Mark {
  id: MarkId;
  name: string;
  /** What the mark does, as the picker says it. */
  line: string;
  group: MarkGroup;
  anchor: Anchor;
  kind: MarkKind;
}

const INFO = {
  ring: { group: "practical", anchor: "body", kind: "still", name: "Spotlight ring", line: "A clean ring in the accent color, a hair outside the alien." },
  star: { group: "practical", anchor: "body", kind: "still", name: "Headliner star", line: "A gold star pinned to the top corner, outlined so it reads on light cards too." },
  eq: { group: "practical", anchor: "body", kind: "energy", name: "Mini EQ", line: "A small badge whose three bars follow the stage, like the On stage chip." },
  pulse: { group: "practical", anchor: "body", kind: "beat", name: "Beat ring", line: "The spotlight ring, thicker on every beat, with a ripple that leaves it." },
  beam: { group: "thematic", anchor: "body", kind: "beat", name: "Beam me up", line: "A tiny saucer hovers overhead and beams down, brighter on every kick." },
  moon: { group: "thematic", anchor: "body", kind: "beat", name: "Little moon", line: "A moon circles the alien once a bar, in time with the song." },
  signal: { group: "thematic", anchor: "head", kind: "beat", name: "Transmission", line: "Radio arcs rise off the head, one wave on every beat: broadcasting to the room." },
  stars: { group: "thematic", anchor: "body", kind: "beat", name: "Constellation", line: "Five stars arch over the alien and light up in turn, one per beat." },
  nebula: { group: "aura", anchor: "body", kind: "energy", name: "Nebula", line: "A soft cloud in the alien’s own skin color that swells as the song gets louder." },
  plasma: { group: "aura", anchor: "body", kind: "energy", name: "Plasma halo", line: "A crackling halo of three colors that spins faster when the song lifts." },
  dust: { group: "aura", anchor: "body", kind: "energy", name: "Stardust", line: "Sparkles drift up around the alien, more as the song gets louder, and burst on the drop." },
  partyHat: { group: "silly", anchor: "head", kind: "beat", name: "Party hat", line: "A striped party hat at a jaunty angle. The pom-pom bounces on the beat; confetti at the drop." },
  shades: { group: "silly", anchor: "head", kind: "moves", name: "Cool shades", line: "Pixel sunglasses drop onto the eyes as the turn starts, and a glint crosses them now and then." },
  cowFan: { group: "silly", anchor: "body", kind: "beat", name: "Biggest fan", line: "A tiny cow cheers beside the alien, waving a glow stick on every beat." },
  stache: { group: "silly", anchor: "head", kind: "beat", name: "Fancy mustache", line: "A curly handlebar mustache whose tips flick up on every beat." },
} as const satisfies Record<MarkId, Omit<Mark, "id">>;

export const MARKS: readonly Mark[] = MARK_IDS.map((id) => ({ id, ...INFO[id] }));
export const MARK: Readonly<Record<MarkId, Mark>> = Object.fromEntries(MARKS.map((m) => [m.id, m])) as Record<MarkId, Mark>;

/** The picker's groups, in its order. */
export const GROUPS: readonly { id: MarkGroup; name: string; line: string }[] = [
  { id: "practical", name: "Practical", line: "clear at 16 to 24 px, 3:1 on light and dark" },
  { id: "thematic", name: "Thematic", line: "space, UFOs and aliens" },
  { id: "aura", name: "Auras", line: "a glow that lives around the alien" },
  { id: "silly", name: "Silly", line: "because it’s a mosh" },
];

export const KIND_LABEL: Record<MarkKind, string> = { still: "Still", moves: "Moves once", beat: "Beat", energy: "Energy" };

/** A mark id from anything: an id this app does not know is the ring. */
export function markOf(id: unknown): MarkId {
  return (MARK_IDS as readonly unknown[]).includes(id) ? (id as MarkId) : DEFAULT_MARK;
}

/** Appearance's "On-stage marks": each member's own pick, or the ring for everyone but you. */
export type OthersMarks = "theirs" | "ring";

/** The mark the room shows on an on-stage member: theirs, or the ring when `others` asks for it
 * and the member is not you. Your own mark always shows. */
export function shownMark(mark: MarkId, others: OthersMarks, mine: boolean): MarkId {
  return mine || others === "theirs" ? mark : DEFAULT_MARK;
}

/** Whether `mark` shows on a saucer, `playing` while that saucer plays a showpiece: head marks
 * stay on through a showpiece, body marks hide. */
export function markShows(mark: MarkId, playing: boolean): boolean {
  return !playing || MARK[mark].anchor === "head";
}

/** Whether the mark moves at all, so the page needs the stage's levels while it shows. */
export const moves = (id: MarkId): boolean => MARK[id].kind !== "still";

/** The alien's own part a head mark takes the place of: while the party hat shows the alien wears
 * no hat, and while the shades show no glasses, so one never sits on the other. */
export const COVERS: Readonly<Partial<Record<MarkId, "hat" | "glasses">>> = { partyHat: "hat", shades: "glasses" };

/** The look an alien wearing `mark` shows: its own, less the part the mark covers. */
export function wearing<L extends { hat: string; glasses: string }>(look: L, mark: MarkId | null): L {
  const part = mark ? COVERS[mark] : undefined;
  return part ? { ...look, [part]: "none" } : look;
}

/** The beat values every moving mark reads, written on its element as `--mk-<key>`. Each is a
 * number: `k` the kick (1 on the beat, falling to 0), `e` the energy (0 to 1), `sp` the plasma's
 * turn, `l0` to `l2` the Mini EQ's bars, `mc`, `ms` and `mf` the moon's place and side, `f0` to
 * `f2` the transmission's arcs, `c0` to `c4` the constellation's stars, `sw` the mustache's flick
 * and `wave` the glow stick's angle in degrees. */
export const POSE_KEYS = ["k", "e", "sp", "l0", "l1", "l2", "mc", "ms", "mf", "f0", "f1", "f2", "c0", "c1", "c2", "c3", "c4", "sw", "wave"] as const;
export type Pose = Record<(typeof POSE_KEYS)[number], number>;

/** What each mark shows when nothing moves: under reduced motion while the stage plays. */
export const STILL: Pose = {
  k: 0, e: 0.6, sp: 12, l0: 0.55, l1: 0.9, l2: 0.4, mc: Math.cos(-0.75), ms: Math.sin(-0.75), mf: 1,
  f0: 1, f1: 0.75, f2: 0.5, c0: 1, c1: 1, c2: 1, c3: 1, c4: 1, sw: 0, wave: -12,
};
/** A silent or paused stage: the still pose, with the Mini EQ's bars at rest as the stage bars are. */
export const SILENT: Pose = { ...STILL, l0: 0, l1: 0, l2: 0 };

const clamp01 = (v: number) => Math.max(0, Math.min(1, v));
/** The energy as the marks show it: 0 for a quiet song, 1 for a loud one. */
export const liveliness = (energy: number): number => clamp01((energy - 0.06) / 0.2);
/** How fast the plasma halo turns at `energy`, in its units a second (100 units go round once). */
export const spinRate = (energy: number): number => 5 + liveliness(energy) * 28;

/** The values at one moment of a playing stage. `beats` is the beat position: the beats heard plus
 * how far into the current one (`Groove.beats`), or null before the first kick, when the parts that
 * follow the beat rest as in the still pose. `levels` is the last `stage://levels` frame's seven bands,
 * 0 to 255 a band, bass first. `spin` is the plasma's turn, which the loop adds up with `spinRate`. */
export function pose(beats: number | null, energy: number, levels: readonly number[], spin: number): Pose {
  const band = (i: number) => clamp01((levels[i] ?? 0) / 255);
  const flow = {
    e: liveliness(energy), sp: spin,
    l0: (band(0) + band(1)) / 2, l1: (band(2) + band(3) + band(4)) / 3, l2: (band(5) + band(6)) / 2,
  };
  if (beats === null) return { ...STILL, ...flow };
  const n = Math.floor(beats);
  const frac = beats - n;
  const k = Math.exp(-frac * 6);
  // The moon goes round once a bar of four beats, in front of the alien on the lower half.
  const turn = (beats / 4) * 2 * Math.PI;
  const ms = Math.sin(turn);
  // Transmission: the arcs light one after another after each beat.
  const arc = (i: number) => (frac >= i * 0.18 ? Math.exp(-(frac - i * 0.18) * 4) : 0);
  // Constellation: one star a beat, with a short tail.
  const star = (j: number) => Math.exp(-((((n - j) % 5) + 5) % 5 + frac) * 1.1);
  return {
    k, ...flow,
    mc: Math.cos(turn), ms, mf: ms > 0 ? 1 : 0,
    f0: arc(0), f1: arc(1), f2: arc(2),
    c0: star(0), c1: star(1), c2: star(2), c3: star(3), c4: star(4),
    sw: k, wave: 26 * Math.sin(beats * Math.PI),
  };
}
