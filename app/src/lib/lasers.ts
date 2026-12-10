// Action lasers: the rules the room overlay, the menu aliens and Settings share. When a member's
// click changes the room, the host sends `room://shot` with the member and the `data-aim` of what
// changed, and every window draws that member's laser at its own copy of it. No Svelte, no DOM and
// no Tauri, so `npm test` runs `lasers.test.ts`. Times are milliseconds the caller passes in.

import type { Laser, NowPlayingView, RoomView } from "./api";
import { LABELS, type MediaKey } from "./presses.ts";
import { chipSub } from "./turns.ts";
import { MODE_LABEL } from "./modes.ts";
import { QUEUE_SOURCE, findMember, fmtElapsed, keyOf } from "./util.ts";

// ---- Looks ----------------------------------------------------------------------------------

/** Laser types, by the byte settings and `Looks` carry. The order never changes; a new one goes at
 * the end. */
export const LASER_TYPES = ["bolt", "beam", "zap", "ribbon", "comet", "beads", "arc"] as const;
export type LaserType = (typeof LASER_TYPES)[number];
/** Impact marks, by byte, under the same rule. */
export const LASER_IMPACTS = ["soot", "burn", "crack", "sparkle", "ripple", "goo"] as const;
export type LaserImpact = (typeof LASER_IMPACTS)[number];

export interface LaserLook { type: LaserType; impact: LaserImpact }
export const DEFAULT_LOOK: LaserLook = { type: "bolt", impact: "soot" };

/** A byte past the list reads as the default, as the Rust side reads it. */
export const typeOf = (byte: number): LaserType => LASER_TYPES[byte] ?? DEFAULT_LOOK.type;
export const impactOf = (byte: number): LaserImpact => LASER_IMPACTS[byte] ?? DEFAULT_LOOK.impact;

export const TYPE_INFO: Record<LaserType, { label: string; blurb: string }> = {
  bolt: { label: "Bolt", blurb: "A quick streak with a hot head." },
  beam: { label: "Beam", blurb: "A steady beam that hums as it reaches out." },
  zap: { label: "Zap", blurb: "A jagged arc that flickers on its way." },
  ribbon: { label: "Ribbon", blurb: "Two strands of light that twist around each other." },
  comet: { label: "Comet", blurb: "A glowing ball that sheds sparks behind it." },
  beads: { label: "Beads", blurb: "A string of light beads, laid one by one." },
  arc: { label: "Arc", blurb: "A lob that curves over to its target." },
};
export const IMPACT_INFO: Record<LaserImpact, { label: string; blurb: string }> = {
  soot: { label: "Soot", blurb: "Soft soot with a hot ring that cools to grey." },
  burn: { label: "Burn", blurb: "A round burn that glows, then cools." },
  crack: { label: "Crack", blurb: "Cracks that spread from a hot core." },
  sparkle: { label: "Sparkle", blurb: "A burst of twinkling stars." },
  ripple: { label: "Ripple", blurb: "Rings that spread like a drop in water." },
  goo: { label: "Goo", blurb: "A splat of violet goo that drips a little." },
};

/** The one place that decides how a member's laser looks. Your own comes from your settings, so a
 * change shows before the room echoes it. A friend's comes from the room's looks, and one the room
 * no longer lists draws in the default. */
export function laserLookOf(member: { idx: number; laser?: Laser }, me: number, mine: { laserType: number; laserImpact: number }): LaserLook {
  if (member.idx === me) return { type: typeOf(mine.laserType), impact: impactOf(mine.laserImpact) };
  if (!member.laser) return DEFAULT_LOOK;
  return { type: typeOf(member.laser.kind), impact: impactOf(member.laser.impact) };
}

// ---- Timing ---------------------------------------------------------------------------------

/** Shots on screen at once; a new one ends the oldest. */
export const MAX_BEAMS = 6;
export const MAX_MARKS = 12;
/** An impact mark fades out over this long. */
export const MARK_MS = 1600;
/** The traced path fades over this long after the impact. */
export const FADE_MS = 220;
/** Reduced motion: the dashed outline shows this long. */
export const OUTLINE_MS = 1500;
/** A removed row, source or seat, or a kicked member, keeps its last box this long, so a shot
 * lands where it was. */
export const GHOST_MS = 2000;
/** A shot whose target is not on screen yet waits this long for the room's state to draw it. */
export const WAIT_MS = 150;
/** A member's alien flies to a menu's control, and home again, in this long. */
export const FLY_MS = 600;

const clamp01 = (t: number) => Math.max(0, Math.min(1, t));
export const easeOutCubic = (t: number) => 1 - (1 - clamp01(t)) ** 3;
export const easeInOutCubic = (t: number) => {
  const x = clamp01(t);
  return x < 0.5 ? 4 * x ** 3 : 1 - (-2 * x + 2) ** 3 / 2;
};

/** How long a shot takes to cross `distance` CSS pixels: 220 ms, up to 420 ms at 800 px or more. */
export function flightMs(distance: number): number {
  return Math.round(220 + 200 * clamp01(distance / 800));
}

// ---- Routes ---------------------------------------------------------------------------------

export interface Pt { x: number; y: number }

/** A repeatable number in [0, 1) for a shot's seed and an index, so a shot draws the same each frame. */
export function noise(seed: number, i: number): number {
  const s = Math.sin(seed * 12.9898 + i * 78.233) * 43758.5453;
  return s - Math.floor(s);
}

/** The strands a shot of `type` draws from `from` to `to`, each from the first point to the last.
 * The head follows the first. `t` is the time since it fired: Zap's jags change every 55 ms and the
 * Ribbon twists. Every strand starts at `from` and ends at `to`. Points are window pixels, so an
 * Arc bows no higher than 8 px from the top. */
export function route(type: LaserType, from: Pt, to: Pt, seed: number, t = 0): Pt[][] {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const len = Math.hypot(dx, dy);
  if (len < 1) return [[from, to]];
  // The normal that points up the screen, so curves bow into open space above the target.
  let nx = dy / len;
  let ny = -dx / len;
  if (ny > 0 || (ny === 0 && nx > 0)) {
    nx = -nx;
    ny = -ny;
  }
  const at = (s: number, off: number): Pt => ({ x: from.x + dx * s + nx * off, y: from.y + dy * s + ny * off });
  const ends = (pts: Pt[]) => [from, ...pts.slice(1, -1), to];
  switch (type) {
    case "zap": {
      const n = 9;
      const frame = Math.floor(t / 55);
      const amp = Math.min(12, 4 + len * 0.05);
      const pts: Pt[] = [];
      for (let i = 0; i <= n; i++) {
        const s = i / n;
        pts.push(at(s, (noise(seed + frame * 31, i) - 0.5) * 2 * amp * Math.sin(Math.PI * s)));
      }
      return [ends(pts)];
    }
    case "ribbon": {
      const amp = Math.min(9, 2 + len * 0.04);
      const waves = Math.max(1.5, Math.round(len / 70));
      const n = Math.round(Math.min(140, Math.max(24, len / 5)));
      const twist = t / 70;
      const strand = (phase: number) => {
        const pts: Pt[] = [];
        for (let i = 0; i <= n; i++) {
          const s = i / n;
          pts.push(at(s, amp * Math.sin(Math.PI * s) * Math.sin(2 * Math.PI * waves * s + phase + twist)));
        }
        return ends(pts);
      };
      return [strand(0), strand(Math.PI)];
    }
    case "arc": {
      // The middle sits `bow` off the line, so it may rise at most to y = 8.
      const room = ny < 0 ? (from.y + dy / 2 - 8) / -ny : Infinity;
      const bow = Math.max(0, Math.min(140, len * 0.28, room));
      const n = 32;
      const pts: Pt[] = [];
      for (let i = 0; i <= n; i++) {
        const s = i / n;
        pts.push(at(s, 4 * bow * s * (1 - s)));
      }
      return [ends(pts)];
    }
    default:
      return [[from, to]];
  }
}

const dist = (a: Pt, b: Pt) => Math.hypot(b.x - a.x, b.y - a.y);

export function lengthOf(points: readonly Pt[]): number {
  let l = 0;
  for (let i = 1; i < points.length; i++) l += dist(points[i - 1], points[i]);
  return l;
}

/** The start of `points` up to `p` of its length: what a head at `p` has traced. */
export function traced(points: readonly Pt[], p: number): Pt[] {
  // Whole at the end, so the head lands on the target exactly.
  if (p >= 1) return [...points];
  const goal = clamp01(p) * lengthOf(points);
  const out: Pt[] = [points[0]];
  let run = 0;
  for (let i = 1; i < points.length; i++) {
    const d = dist(points[i - 1], points[i]);
    if (run + d >= goal) {
      const k = d === 0 ? 0 : (goal - run) / d;
      out.push({ x: points[i - 1].x + (points[i].x - points[i - 1].x) * k, y: points[i - 1].y + (points[i].y - points[i - 1].y) * k });
      return out;
    }
    run += d;
    out.push(points[i]);
  }
  return out;
}

/** Points every `step` px along `points`, from its start. */
export function along(points: readonly Pt[], step: number): Pt[] {
  const total = lengthOf(points);
  const out: Pt[] = [];
  for (let s = 0; s <= total + 0.01; s += step) out.push(traced(points, total === 0 ? 0 : s / total).at(-1)!);
  return out;
}

export const pathD = (points: readonly Pt[]) => points.map((p, i) => `${i ? "L" : "M"}${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join(" ");

// ---- Targets --------------------------------------------------------------------------------

/** What a shot hits, parsed from the `aim` Rust sends. */
export type Aim =
  | { kind: "mode" }
  | { kind: "stage" }
  | { kind: "skip" }
  | { kind: "seek"; permille: number }
  | { kind: "repeat"; id: number }
  | { kind: "effects"; id: number }
  | { kind: "queue-row"; id: number }
  | { kind: "source"; member: number; source: number }
  | { kind: "seat"; member: number; source: number }
  | { kind: "member"; idx: number }
  | { kind: "key"; action: MediaKey }
  | { kind: "turns"; pass: boolean };

const KEY_WORD: Record<MediaKey, string> = { previous: "previous", playPause: "play-pause", next: "next" };
const WORD_KEY = Object.fromEntries(Object.entries(KEY_WORD).map(([k, w]) => [w, k])) as Record<string, MediaKey>;
const MAX_U32 = 0xffff_ffff;

/** The `data-aim` each target element carries. The song line carries "seek": a seek lands along it
 * at its permille. Containers carry "stage-bar", "stage", "members" and "queue". */
export const AIM = {
  mode: "mode",
  stage: "stage",
  skip: "skip",
  seek: "seek",
  stageBar: "stage-bar",
  members: "members",
  queue: "queue",
  turns: "turns",
  repeat: (id: number) => `repeat:${id}`,
  effects: (id: number) => `effects:${id}`,
  row: (id: number) => `queue-row:${id}`,
  source: (member: number, source: number) => `source:${member}/${source}`,
  seat: (member: number, source: number) => `seat:${member}/${source}`,
  member: (idx: number) => `member:${idx}`,
  key: (action: MediaKey) => `key:${KEY_WORD[action]}`,
  /** `inner` inside the element `outer` aims at, for a target every seat has: one seat's seek line. */
  inside: (outer: string, inner: string) => `${outer} ${inner}`,
} as const;

/** The last aim of an `AIM.inside` path, or the aim itself. */
export const innermost = (id: string) => id.slice(id.lastIndexOf(" ") + 1);

/** What a seek by `from` moved. The host reads a seek only from a queue's owner, so in Multi it is
 * the seat of `from`'s queue, which may be any seat; elsewhere it is the stage. */
export function seekedPlay(view: Pick<RoomView, "mode" | "seats" | "nowPlaying">, from: number): NowPlayingView | null {
  if (view.mode.kind !== "multi") return view.nowPlaying;
  return view.seats.find((s) => s.key.member === from && s.key.source === QUEUE_SOURCE) ?? null;
}

const uint = (s: string, max: number): number | null => {
  if (!/^(0|[1-9][0-9]{0,9})$/.test(s)) return null;
  const n = Number(s);
  return n <= max ? n : null;
};

/** Reads an aim string. Null for a kind this build does not know or an argument out of range, so a
 * newer host can add targets an older app skips. */
export function parseAim(s: string): Aim | null {
  const i = s.indexOf(":");
  const kind = i < 0 ? s : s.slice(0, i);
  const arg = i < 0 ? null : s.slice(i + 1);
  if (arg === null) return kind === "mode" || kind === "stage" || kind === "skip" ? { kind } : null;
  switch (kind) {
    case "seek": {
      const permille = uint(arg, 1000);
      return permille === null ? null : { kind, permille };
    }
    case "repeat":
    case "effects":
    case "queue-row": {
      const id = uint(arg, MAX_U32);
      return id === null ? null : { kind, id };
    }
    case "source":
    case "seat": {
      const [m, src, extra] = arg.split("/");
      const member = uint(m ?? "", 255);
      const source = uint(src ?? "", 255);
      return member === null || source === null || extra !== undefined ? null : { kind, member, source };
    }
    case "member": {
      const idx = uint(arg, 255);
      return idx === null ? null : { kind, idx };
    }
    case "key": {
      const action = Object.hasOwn(WORD_KEY, arg) ? WORD_KEY[arg] : undefined;
      return action ? { kind, action } : null;
    }
    case "turns":
      return arg === "sequence" || arg === "pass" ? { kind, pass: arg === "pass" } : null;
    default:
      return null;
  }
}

/** The `data-aim` of the element an aim names. */
export function aimId(a: Aim): string {
  switch (a.kind) {
    case "seek":
      return AIM.seek;
    case "repeat":
      return AIM.repeat(a.id);
    case "effects":
      return AIM.effects(a.id);
    case "queue-row":
      return AIM.row(a.id);
    case "source":
      return AIM.source(a.member, a.source);
    case "seat":
      return AIM.seat(a.member, a.source);
    case "member":
      return AIM.member(a.idx);
    case "key":
      return AIM.key(a.action);
    case "turns":
      return AIM.turns;
    default:
      return a.kind;
  }
}

/** Where a shot lands, nearest first: the element itself, then the containers that hold it in some
 * layout. A row this layout does not show (Open mode shows only your own queue) lands on its
 * owner's card. Clipping and the 2 s ghost of a removed row are the overlay's part. */
export function chain(a: Aim, from: number, view: Pick<RoomView, "queue" | "nowPlaying" | "mode" | "seats">): string[] {
  const owner = (id: number) => {
    const q = view.queue.find((e) => e.id === id);
    return q ? [AIM.member(q.owner)] : [];
  };
  switch (a.kind) {
    case "skip":
    case "seek":
    case "key": {
      if (view.mode.kind !== "multi") return [aimId(a), AIM.stageBar, AIM.stage];
      // Every seat has these controls, and only a seek's shot says whose seat it was.
      const seat = a.kind === "seek" ? seekedPlay(view, from) : null;
      if (!seat) return [AIM.stage];
      const at = AIM.seat(seat.key.member, seat.key.source);
      return [AIM.inside(at, AIM.seek), AIM.inside(at, AIM.stageBar), at, AIM.stage];
    }
    case "repeat":
    case "effects":
      return [aimId(a), ...(view.nowPlaying?.entry === a.id ? [AIM.stageBar] : []), AIM.row(a.id), ...owner(a.id), AIM.queue];
    case "queue-row":
      return [aimId(a), ...owner(a.id), AIM.queue];
    case "source":
      return [aimId(a), AIM.member(a.member), AIM.members];
    case "member":
      return [aimId(a), AIM.members];
    case "turns":
      return [aimId(a), AIM.stage];
    case "seat":
      return [aimId(a), AIM.stage];
    default:
      return [aimId(a)];
  }
}

/** `room://shot`, read at the boundary. Null when anything in it is off. */
export function parseShot(raw: unknown): { from: number; aim: Aim } | null {
  if (!raw || typeof raw !== "object") return null;
  const { from, aim } = raw as { from?: unknown; aim?: unknown };
  if (typeof from !== "number" || !Number.isInteger(from) || from < 0 || from > 255 || typeof aim !== "string") return null;
  const a = parseAim(aim);
  return a ? { from, aim: a } : null;
}

// ---- Menus ----------------------------------------------------------------------------------

/** The menus that cover the room, as `set_menu` and `room://busy` name them. */
export const MENUS = ["other", "settings", "library", "share", "invite", "sequencer", "temperament", "favorites"] as const;
export type MenuName = (typeof MENUS)[number];
export const MENU_LABEL: Record<MenuName, string> = {
  other: "In a menu",
  settings: "Settings",
  library: "Library",
  share: "Share",
  invite: "Invite links",
  sequencer: "Sequencer",
  temperament: "Temperament",
  favorites: "Favorites",
};
/** A member at work in a menu. */
export interface Busy { member: number; menu: MenuName }

/** `room://busy`, read at the boundary: malformed entries go, an unknown menu reads as "other",
 * and a member listed twice keeps the last. */
export function parseBusy(raw: unknown): Busy[] {
  if (!Array.isArray(raw)) return [];
  const by = new Map<number, MenuName>();
  for (const e of raw.slice(0, 64)) {
    if (!e || typeof e !== "object") continue;
    const { member, menu } = e as { member?: unknown; menu?: unknown };
    if (typeof member !== "number" || !Number.isInteger(member) || member < 0 || member > 255) continue;
    by.set(member, typeof menu === "string" && (MENUS as readonly string[]).includes(menu) ? (menu as MenuName) : "other");
  }
  return [...by].map(([member, menu]) => ({ member, menu }));
}

/** The menu that covers the room here, or null. Only one modal is open at a time; Settings opens
 * over the rest. */
export function openMenu(open: { temperament: boolean; settings: boolean; library: boolean; favorites: boolean; share: boolean; invite: boolean; sequencer: boolean }): MenuName | null {
  // The Temperament sheet can open over Settings, so it comes first.
  if (open.temperament) return "temperament";
  if (open.settings) return "settings";
  if (open.library) return "library";
  if (open.favorites) return "favorites";
  if (open.share) return "share";
  if (open.invite) return "invite";
  if (open.sequencer) return "sequencer";
  return null;
}

/** Where a friend's alien goes to work, as selectors, nearest first: the control that opens the
 * menu, or the way to it (Favorites opens from Settings, so the settings button names both), else,
 * for a menu this window has no control for (Invite links on a guest's window), the member's own
 * card. */
export function menuSpots(menu: MenuName, member: number): string[] {
  return [`[data-opens~="${menu}"]`, `[data-aim="${AIM.member(member)}"]`];
}

/** The sideways offset of the `i`th place an alien tries beside a control: 0, then right and left in turn. */
export const spread = (i: number, gap = 46) => (i === 0 ? 0 : Math.ceil(i / 2) * gap * (i % 2 ? 1 : -1));
/** One tag names every alien at a control: "bo", "bo, cy", or "bo + 2". */
export const crowd = (names: string[]) => (names.length <= 2 ? names.join(", ") : `${names[0]} + ${names.length - 1}`);

// ---- Screen readers -------------------------------------------------------------------------

/** One line every 3 s at most. */
export const SAY_GAP_MS = 3000;

/** The polite live region's queue: lines wait for the gap, then the newest is read and the rest are
 * counted. */
export interface Herald { lastAt: number | null; waiting: string[] }
export const QUIET: Herald = { lastAt: null, waiting: [] };

export const hear = (h: Herald, line: string): Herald => ({ ...h, waiting: [...h.waiting, line] });

/** When the next line may be read, or null with nothing waiting. */
export function speakAt(h: Herald): number | null {
  if (!h.waiting.length) return null;
  return h.lastAt === null ? 0 : h.lastAt + SAY_GAP_MS;
}

/** The line to read at `now`, if one is due: the newest, and how many more changes came. */
export function speak(h: Herald, now: number): { herald: Herald; text: string } | null {
  const at = speakAt(h);
  if (at === null || now < at) return null;
  const rest = h.waiting.length - 1;
  const newest = h.waiting[rest];
  const text = rest ? `${newest}, and ${rest} more ${rest === 1 ? "change" : "changes"}` : newest;
  return { herald: { lastAt: now, waiting: [] }, text };
}

/** A place a member's alien shows on this screen: at work in a menu, its saucer in the sky, on a card
 * (its avatar in Everyone here, its first row in Ready to play), or the button that holds every alien.
 * `shows` is that the eye can find it: in view, under no open panel, and for a saucer not faded out of
 * a control's way; `laidOut`, that the layout gives it a box at all. */
export interface Spot {
  kind: "work" | "saucer" | "card" | "crew";
  laidOut: boolean;
  shows: boolean;
}

/** Where a member's laser starts, of its spots in page order: the alien at work while there is one
 * (unless `home`), else its saucer when that shows, else the first card or saucer that shows, else the
 * first laid out, so a row scrolled out of its list still says which way, else the crew button. */
export function originOf<S extends Spot>(spots: readonly S[], home = false): S | undefined {
  const first = (xs: S[]) => xs.find((s) => s.shows) ?? xs.find((s) => s.laidOut);
  const of = (...kinds: Spot["kind"][]) => spots.filter((s) => kinds.includes(s.kind));
  return (home ? undefined : first(of("work"))) ?? of("saucer").find((s) => s.shows) ?? first(of("card", "saucer")) ?? first(of("crew"));
}

/** What a window knows besides the room when it words a shot. */
export interface Witness {
  /** Names and titles as last seen, so a kicked member or a removed song still has one. */
  names: ReadonlyMap<number, string>;
  titles: ReadonlyMap<number, string>;
  /** Members who joined a moment ago: a shot at one of them is the host letting them in. */
  newcomers: ReadonlySet<number>;
  /** Seats taken a moment ago, by `keyOf`: a shot at one of them is its member taking it. */
  newSeats: ReadonlySet<string>;
  /** The song that left the stage a moment ago, which a skip names. */
  skipped: string | null;
  /** Queue rows that came in a moment ago and no line has told of yet. The state reaches a window
   * before the shot that made it, and only a row's owner adds it, so a shot at any other row still
   * in the queue, or from anyone but its owner, moved it. */
  newRows: ReadonlySet<number>;
  /** The newest queue row this window already told of for the shooter: a row's line counts the
   * shooter's rows after it, since rows dropped in together settle into one shot at the last. */
  toldRow: number;
  /** The spotlight toast shows: the room already says the stage is free. */
  spotlight: boolean;
  /** The heard length of the song a seek moved, `seekedPlay`'s. */
  stageMs: number | null;
}

/** The seat a line from `from` at `a` has told of, by `keyOf`: its member's take, or its share, which
 * takes a seat on its own in Multi. A later shot there from its member is a level, not a take. */
export function toldSeat(from: number, a: Aim): string | null {
  return (a.kind === "seat" || a.kind === "source") && a.member === from ? keyOf(a.member, a.source) : null;
}

/** The line a screen reader hears for a shot, or null: your own change, or one the room already
 * announces (a new host, the free stage). Peer text, so callers render it as text. */
export function shotLine(from: number, a: Aim, view: RoomView, w: Witness): string | null {
  if (from === view.me) return null;
  const name = (idx: number) => findMember(view, idx)?.name ?? w.names.get(idx) ?? "Someone";
  const who = name(from);
  const entry = (id: number) => view.queue.find((q) => q.id === id);
  const title = (id: number) => entry(id)?.title ?? w.titles.get(id) ?? "a song";
  switch (a.kind) {
    case "mode":
      if (view.mode.kind !== "roundRobin") return `${who} set the room to ${MODE_LABEL[view.mode.kind]} mode`;
      return view.turns
        ? `${who} set the room to Round robin, ${chipSub(view.turns)}`
        : `${who} set the room to Round robin, ${Math.round(view.mode.turnMs / 1000)} s turns`;
    case "stage":
      if (view.mode.kind === "multi") return `${who} changed who is on stage`;
      return view.nowPlaying ? `${who} put ${view.nowPlaying.title} on stage` : `${who} cleared the stage`;
    case "skip":
      return `${who} skipped ${w.skipped ?? "a song"}`;
    case "seek":
      return w.stageMs ? `${who} moved the song to ${fmtElapsed((a.permille / 1000) * w.stageMs)}` : `${who} moved the song along`;
    case "repeat": {
      const e = entry(a.id);
      if (!e) return null;
      if (e.repeat.kind === "loop") return `${who} looped ${e.title}`;
      if (e.repeat.kind === "times") return `${who} set ${e.title} to play ${e.repeat.more + 1} times`;
      return `${who} stopped repeating ${e.title}`;
    }
    case "effects":
      return entry(a.id) ? `${who} changed the effects on ${title(a.id)}` : null;
    case "queue-row": {
      // The member's engine removes a track it cannot play, so a removal names no one.
      if (!entry(a.id)) return `${title(a.id)} left the queue`;
      if (!w.newRows.has(a.id) || entry(a.id)?.owner !== from) return `${who} moved ${title(a.id)}`;
      const n = view.queue.filter((e) => e.owner === from && e.id > w.toldRow && e.id <= a.id).length;
      return n > 1 ? `${who} queued ${n} songs` : `${who} queued ${title(a.id)}`;
    }
    case "source": {
      if (a.member === from) {
        const s = findMember(view, from)?.sources.find((x) => x.id === a.source);
        if (s) return `${who} shared ${s.label}`;
        return w.spotlight ? null : `${who} stopped sharing`;
      }
      const voted = findMember(view, from)?.vote;
      if (voted?.member === a.member && voted.source === a.source) {
        const label = findMember(view, a.member)?.sources.find((x) => x.id === a.source)?.label;
        return `${who} voted for ${name(a.member)}'s ${label ?? "source"}`;
      }
      return `${who} took back a vote`;
    }
    case "seat": {
      const seat = view.seats.find((s) => s.key.member === a.member && s.key.source === a.source);
      if (!seat) return a.member === from ? `${who} left the stage` : `${who} took ${name(a.member)} off the stage`;
      if (a.member === from && w.newSeats.has(keyOf(a.member, a.source))) return `${who} put ${seat.title} on stage`;
      return `${who} set ${a.member === from ? "their" : `${name(a.member)}'s`} seat to ${seat.level}%`;
    }
    case "member": {
      if (a.idx === view.host && from !== a.idx) return null;
      const them = name(a.idx);
      if (!findMember(view, a.idx)) return `${who} removed ${them}`;
      if (view.heir === a.idx) return `${who} made ${them} the next host`;
      if (w.newcomers.has(a.idx)) return `${who} let ${them} in`;
      return `${who} changed who hosts next`;
    }
    case "key": {
      // In Multi the shot does not say which seat's player answered.
      const owner = view.nowPlaying && view.mode.kind !== "multi" ? name(view.nowPlaying.key.member) : null;
      return `${who} pressed ${LABELS[a.action]}${owner ? ` on ${owner}'s player` : ""}`;
    }
    case "turns":
      return a.pass ? `${who} passed the turn` : `${who} changed the sequence`;
  }
}
