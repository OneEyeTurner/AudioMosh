import { clamp01 } from "./pose.ts";
import type { Roll } from "./roll.ts";

export interface Pt { x: number; y: number }
export interface Rect { x: number; y: number; w: number; h: number }

/** How loud the song is: quiet, loud, or in the few seconds after the drop. */
export type Mood = "quiet" | "loud" | "drop";
/** What the swarm patterns' odds read: the drop counts as loud. */
export type Calm = "calm" | "loud";
export const CALM_OF: Readonly<Record<Mood, Calm>> = { quiet: "calm", loud: "loud", drop: "loud" };

export type Role = "perform" | "crew" | null;

/** The box around a saucer's art and its name tag, from the saucer's middle: half its width and
 * height, how far the box's middle sits below the saucer's, and the top and bottom edges. */
export interface Foot { hw: number; hh: number; dy: number; top: number; bottom: number }

/** One saucer in flight. Everything the step reads or writes about it, and nothing about how it is drawn. */
export interface Craft {
  /** The member's index: the same on every screen. */
  idx: number;
  x: number; y: number; vx: number; vy: number;
  away: boolean;
  /** Its radius, for staying off the controls. */
  r: number;
  foot: Foot;
  /** The performer of a showpiece, or the second saucer of one that takes two. */
  role: Role;
  /** The performer a crew saucer flies to and docks with. */
  dockTo: Craft | null;
  docked: boolean;
  dockDy: number;
  /** A rush in the mosh pit: at whom, until when. */
  rush: { to: Craft; until: number } | null;
  /** The beat it last rushed on, so it sits out the next. */
  rushBeat: number;
  /** A flyby dash across the sky. */
  dash: { dir: number; until: number } | null;
  crashAt: number;
  crashWith: Craft | null;
  /** The pattern slot it flies to. */
  slot: number;
  /** Kept off the controls, the open space has no room for it: it neither flies nor shows. */
  hid: boolean;
}

export function newCraft(idx: number, x = 0, y = -60): Craft {
  return {
    idx, x, y, vx: 0, vy: 90, away: false, r: 30, foot: footprint(0.68, 0), role: null, dockTo: null, docked: false, dockDy: 0,
    rush: null, rushBeat: -1e9, dash: null, crashAt: -1e9, crashWith: null, slot: 0, hid: false,
  };
}

export const MAX_SPEED = 150;
export const RUSH_SPEED = 360;
/** The gap kept around a saucer's art and tag. Inside it a gentle push parts two saucers; past it a hard one does. */
export const PAD = 5;
/** How near a control a saucer's art and tag come before the control pushes it away. */
const REACH = 14;
export const MARGIN = 10;
const PHI = 2.39996;

/** The footprint of a saucer drawn at scale `k` under a name tag `tagW` wide. */
export function footprint(k: number, tagW: number): Foot {
  const top = -20 - 26 * k, bottom = 22 + 50 * k;
  return { hw: Math.max(54 * k, tagW / 2) + PAD, hh: (bottom - top) / 2 + PAD, dy: (top + bottom) / 2, top, bottom };
}

/** Where a saucer of radius `r` fits in the room's bounds `b` clear of every panel, on a grid of `cell` px. */
export function openSky(b: Rect, panels: readonly Rect[], r: number, cell = 24): Pt[] {
  const out: Pt[] = [];
  for (let y = b.y + r; y <= b.y + b.h - r; y += cell)
    for (let x = b.x + r; x <= b.x + b.w - r; x += cell)
      if (!panels.some((p) => x > p.x - r * 0.6 - MARGIN && x < p.x + p.w + r * 0.6 + MARGIN && y > p.y - r * 0.5 - MARGIN && y < p.y + p.h + r * 0.5 + MARGIN)) out.push({ x, y });
  return out;
}

export const inRect = (x: number, y: number, k: Rect, px: number, py: number): boolean =>
  x > k.x - px && x < k.x + k.w + px && y > k.y - py && y < k.y + k.h + py;

/** Whether a saucer's art or name tag lies on the control kept clear in `k`: the room fades such a saucer. */
export const covers = (c: Craft, k: Rect): boolean => inRect(c.x, c.y + c.foot.dy, k, c.foot.hw - PAD, c.foot.hh - PAD);

/** The sides of a box in the sky, in px. */
export interface Sides { left: number; top: number; right: number; bottom: number }
/** A side that no panel bounds lies this far off. */
export const FAR = 1e4;

/** The box round a saucer's art and name tag that holds no panel: what the saucer draws past them is
 * cut at the nearest panel's edge. Null when a panel lies on the art or the tag. */
export function openRound(c: Craft, panels: readonly Rect[]): Sides | null {
  const hw = c.foot.hw - PAD, l = c.x - hw, r = c.x + hw, t = c.y + c.foot.top, b = c.y + c.foot.bottom;
  const open = { left: -FAR, top: -FAR, right: FAR, bottom: FAR };
  for (const p of panels) {
    const left = l - p.x - p.w, above = t - p.y - p.h, right = p.x - r, below = p.y - b, gap = Math.max(left, above, right, below);
    if (gap < 0) return null;
    if (gap === above) open.top = Math.max(open.top, p.y + p.h);
    else if (gap === below) open.bottom = Math.min(open.bottom, p.y);
    else if (gap === left) open.left = Math.max(open.left, p.x + p.w);
    else open.right = Math.min(open.right, p.x);
  }
  return open;
}

/** Kept off the controls, the open space: of the boxes in the room `b` that no panel lies in, the one
 * that holds the most footprints of `gx` x `gy`, then the largest. Null when none holds one. */
export function openBox(b: Rect, panels: readonly Rect[], gx: number, gy: number): Rect | null {
  const across = (v: number) => Math.min(b.y + b.h, Math.max(b.y, v));
  const tops = new Set([b.y, ...panels.map((p) => across(p.y + p.h))]), bottoms = new Set([b.y + b.h, ...panels.map((p) => across(p.y))]);
  let best: Rect | null = null, most = 0;
  for (const top of tops) for (const bottom of bottoms) {
    const h = bottom - top;
    if (h < gy) continue;
    const blocks = panels.filter((p) => p.y < bottom && p.y + p.h > top).sort((p, q) => p.x - q.x);
    let x = b.x;
    for (const p of [...blocks, { x: b.x + b.w, w: 0 }]) {
      const w = Math.min(p.x, b.x + b.w) - x, n = Math.floor(w / gx) * Math.floor(h / gy);
      if (n > most || (n && n === most && w * h > best!.w * best!.h)) { best = { x, y: top, w, h }; most = n; }
      x = Math.max(x, p.x + p.w);
    }
  }
  return best;
}

/** Where a saucer's middle may go to keep its footprint `f` inside `r`, or null when it does not fit. */
export function within(f: Foot, r: Rect): Rect | null {
  const w = r.w - 2 * f.hw, h = r.h - 2 * f.hh;
  return w < 0 || h < 0 ? null : { x: r.x + f.hw, y: r.y + f.hh - f.dy, w, h };
}

/** Kept off the controls, who flies: by member index, each saucer whose footprint still fits beside
 * the ones before it in a row of the open space. The rest hide. With the setting off, none hides. */
export function stow(crafts: readonly Craft[], w: World): void {
  const open = w.open;
  let rows = open ? Math.floor(open.h / w.gy) : 0, left = open?.w ?? 0;
  for (const c of [...crafts].sort((p, q) => p.idx - q.idx)) {
    const wide = 2 * c.foot.hw;
    if (wide > left && rows > 1 && wide <= open!.w) { rows--; left = open!.w; }
    c.hid = w.offControls && (!rows || wide > left || !within(c.foot, open!));
    if (!c.hid) left -= wide;
  }
}

/** Puts `c` back inside `r` when it has left it, and turns it round, as the room's edge does. */
function hold(c: Craft, r: Rect): void {
  const turn = () => { if (c.dash) c.dash.dir *= -1; };
  if (c.x < r.x) { c.x = r.x; c.vx = Math.abs(c.vx) * 0.9 + 8; turn(); }
  if (c.x > r.x + r.w) { c.x = r.x + r.w; c.vx = -Math.abs(c.vx) * 0.9 - 8; turn(); }
  if (c.y < r.y) { c.y = r.y; c.vy = Math.abs(c.vy) * 0.9 + 6; }
  if (c.y > r.y + r.h) { c.y = r.y + r.h; c.vy = -Math.abs(c.vy) * 0.9 - 6; }
}

/** The swarm's middle, which the drifting patterns circle: it moves from gap to gap. */
export interface Swarm { x: number; y: number; tx: number; ty: number; until: number; n: number }

/** What the patterns read each frame. */
export interface Form {
  pattern: Pattern;
  /** The 8-bar section of the song, which the pattern was rolled for. */
  section: number;
  bar: number;
  /** The beat position, fractions included. */
  bt: number;
  /** How long a beat lasts, in ms. */
  beatMs: number;
  energy: number;
  /** 1 on the beat, falling to 0. */
  kick: number;
  /** The members who love the song and are here. */
  lovers: ReadonlySet<number>;
}

export interface World {
  bounds: Rect;
  /** Keep aliens off the controls: the saucers keep to `open`. */
  offControls: boolean;
  /** The open space, from `openBox`, while `offControls`. */
  open: Rect | null;
  /** The room's body, where reduced motion parks saucers when the sky has no room. */
  body: Rect;
  panels: Rect[];
  sky: Pt[];
  keep: Rect[];
  swarm: Swarm;
  foot: Foot;
  /** The grid a pattern lays the room out in: a saucer's width and height, footprint included. */
  gx: number;
  gy: number;
  form: Form;
  /** What the slots were last assigned for, so they are assigned again only when it changes. */
  assigned: string;
  roll: Roll;
}

/** What a pattern reads when it lays the room out, in footprint units. */
export interface Frame {
  b: Rect; cx: number; cy: number; gx: number; gy: number;
  t: number;
  bt: number; bar: number; energy: number; kick: number;
  lovers: ReadonlySet<number>;
}
/** A place in a layout. A slot with a role `g` goes only to a saucer the pattern gave that role. */
export interface Slot extends Pt { g?: string | number }

/** What a pattern may do on a beat. `n` counts the beats this app heard; `key` names the beat the
 * same on every screen, which is what a roll reads. */
export interface BeatCtx { n: number; key: number; now: number; crafts: Craft[]; mood: Mood; roll: Roll }

export interface Pattern {
  id: string;
  name: string;
  emote: string;
  what: string;
  /** How likely the room rolls this pattern in a calm or a loud bar, given the share of members who love the song. */
  odds(mood: Calm, love: number): number;
  layout(list: Craft[], f: Frame): Slot[];
  beat?(c: BeatCtx): void;
}

export function newWorld(roll: Roll, bounds: Rect): World {
  const foot = footprint(0.68, 0);
  return {
    bounds, offControls: false, open: null, body: bounds, panels: [], sky: [], keep: [], foot, gx: 2 * foot.hw, gy: 2 * foot.hh, assigned: "", roll,
    swarm: { x: bounds.x + bounds.w / 2, y: bounds.y + bounds.h / 2, tx: bounds.x + bounds.w / 2, ty: bounds.y + bounds.h / 2, until: 0, n: 0 },
    form: { pattern: PATTERNS[0], section: 0, bar: 0, bt: 0, beatMs: 500, energy: 0, kick: 0, lovers: new Set() },
  };
}

export const scaleFor = (members: number): number => (members <= 6 ? 0.8 : members <= 10 ? 0.68 : 0.58);

/** Sizes the saucers and the layout grid for the room: each saucer's footprint from its name tag's
 * width, `world.foot` for a saucer with no tag, and the grid a pattern lays out in (a saucer's
 * width, taken from the middle one, and its height). Call it when the room, the members or a
 * name tag changes size. */
export function sizeWorld(w: World, crafts: Craft[], tagWidth: (c: Craft) => number): void {
  const k = scaleFor(crafts.length), foot = footprint(k, 0);
  for (const c of crafts) { c.r = 50 * k; c.foot = footprint(k, tagWidth(c)); }
  const hws = crafts.map((c) => c.foot.hw).sort((p, q) => p - q);
  w.foot = foot;
  w.gx = 2 * (hws[hws.length >> 1] ?? foot.hw);
  w.gy = 2 * foot.hh;
}

/** The box the patterns lay the saucers out in: the open space while kept off the controls, else the room. */
const arena = (w: World): Rect => (w.offControls && w.open ? w.open : w.bounds);

function pickCenter(w: World, now: number): void {
  const b = arena(w), sw = w.swarm, pad = Math.min(b.w, b.h) * 0.25;
  const n = ++sw.n, r1 = w.roll("center", n), r2 = w.roll("center-x", n), r3 = w.roll("center-y", n);
  const inner = { x: b.x + pad, y: b.y + pad, w: b.w - 2 * pad, h: b.h - 2 * pad };
  const open = w.offControls ? [] : w.sky.filter((p) => inRect(p.x, p.y, inner, 0, 0));
  const p = open.length && r1 < 0.75 ? open[Math.floor(r2 * open.length)] : { x: inner.x + r2 * inner.w, y: inner.y + r3 * inner.h };
  sw.tx = p.x; sw.ty = p.y; sw.until = now + 6000 + r1 * 5000;
}

const sunflower = (i: number, k: number, f: Frame, spin: number): Pt => {
  const a = i * PHI + spin, r = k * Math.sqrt(i + 0.5);
  return { x: f.cx + Math.cos(a) * r * f.gx, y: f.cy + Math.sin(a) * r * f.gy };
};
const wobble = (p: Pt, c: Craft, f: Frame, k: number): Pt => ({ x: p.x + Math.sin(f.t / 1.7 + c.idx * 2.3) * f.gx * k, y: p.y + Math.cos(f.t / 2.1 + c.idx * 1.7) * f.gy * k });

/** Squeeze a layout that is wider or taller than the room, keeping its area, then slide it inside. */
export function fit(pts: readonly Pt[], f: Frame, cx = f.cx, cy = f.cy): Pt[] {
  const b = f.b, xs = pts.map((p) => p.x - cx), ys = pts.map((p) => p.y - cy);
  const span = (v: number[]) => Math.max(...v) - Math.min(...v) || 1, aw = b.w - f.gx, ah = b.h - f.gy;
  let sx = Math.min(1, aw / span(xs)), sy = Math.min(1, ah / span(ys));
  if (sx < 1) sy = Math.min(1 / sx, ah / span(ys));
  else if (sy < 1) sx = Math.min(1 / sy, aw / span(xs));
  const lo = (v: number[], s: number) => Math.min(...v) * s, hi = (v: number[], s: number) => Math.max(...v) * s;
  const mx = Math.max(b.x + f.gx / 2 - lo(xs, sx), Math.min(b.x + b.w - f.gx / 2 - hi(xs, sx), cx));
  const my = Math.max(b.y + f.gy / 2 - lo(ys, sy), Math.min(b.y + b.h - f.gy / 2 - hi(ys, sy), cy));
  return pts.map((_, i) => ({ x: mx + xs[i] * sx, y: my + ys[i] * sy }));
}

/** A point on the room's edge, inset by a footprint, from 0 to 1 clockwise from the top left. */
function edgeAt(p: number, f: Frame): Pt {
  const b = f.b, ex = f.gx * 0.55, ey = f.gy * 0.55, w = b.w - 2 * ex, h = b.h - 2 * ey;
  let d = (((p % 1) + 1) % 1) * 2 * (w + h);
  if (d < w) return { x: b.x + ex + d, y: b.y + ey };
  if ((d -= w) < h) return { x: b.x + ex + w, y: b.y + ey + d };
  if ((d -= h) < w) return { x: b.x + ex + w - d, y: b.y + ey + h };
  return { x: b.x + ex, y: b.y + ey + h - (d - w) };
}

export const RUSH: Readonly<Record<Mood, number>> = { quiet: 0.05, loud: 0.12, drop: 0.3 };

/** The mosh pit on a beat: who rushes whom is the same on every screen. A saucer that just rushed
 * sits out the next beat, so a free beat rushes at r / (1 - r) and the share of beats comes out at r. */
export function rushes({ n, key, now, crafts, mood, roll }: BeatCtx): void {
  const r = RUSH[mood];
  for (const c of crafts) {
    if (c.hid || c.away || c.role || c.dockTo || n - c.rushBeat < 2 || roll(c.idx, "rush", key) >= r / (1 - r)) continue;
    const marks = crafts.filter((o) => o !== c && !o.hid && !o.away && !o.role && !o.dockTo);
    if (!marks.length) continue;
    c.rush = { to: marks[Math.floor(roll(c.idx, "rush-to", key) * marks.length)], until: now + 1000 };
    c.rushBeat = n;
  }
}

export const PATTERNS: readonly Pattern[] = [
  { id: "drift", name: "Drift", emote: "☁️", odds: (mood) => (mood === "calm" ? 4 : 1),
    what: "A loose cloud around a middle that drifts from gap to gap.",
    layout: (list, f) => fit(list.map((c, i) => wobble(sunflower(i, 0.62, f, f.t / 9), c, f, 0.1)), f) },
  { id: "wave", name: "Stadium wave", emote: "🌊", odds: (mood) => (mood === "calm" ? 2 : 3),
    what: "Rows across the room. A wave runs along them, one saucer a beat, higher the louder the song, and turns round every four bars.",
    layout(list, f) {
      const n = list.length, rows = Math.ceil(n / Math.max(1, Math.floor((f.b.w - 24) / (1.2 * f.gx)))), per = Math.ceil(n / rows), dx = Math.min(1.6 * f.gx, (f.b.w - f.gx) / Math.max(1, per - 1));
      const amp = f.gy * (0.15 + 0.3 * clamp01((f.energy - 0.08) / 0.15)), back = (f.bar >> 2) % 2 === 1, crest = (f.bt % (per + 2)) - 1;
      return list.map((_, i) => {
        const r = Math.floor(i / per), j = i % per, inRow = Math.min(per, n - r * per), col = back ? inRow - 1 - j : j;
        const lift = Math.exp(-((col - crest) ** 2) / 0.8);
        return { x: f.b.x + f.b.w / 2 + (j - (inRow - 1) / 2) * dx, y: f.b.y + f.b.h / 2 + (r - (rows - 1) / 2) * f.gy * 1.4 - lift * amp - f.kick * 3 };
      });
    } },
  { id: "fans", name: "Fan club", emote: "💞", odds: (_mood, love) => (love > 0 ? 2 : 0),
    what: "Whoever loves the song crowds the middle and bounces; everyone else hangs back along the edges. Never picked when nobody loves the song.",
    layout(list, f) {
      const fans = list.filter((c) => f.lovers.has(c.idx)), rest = list.filter((c) => !f.lovers.has(c.idx)), at = new Map<Craft, Slot>();
      fit(fans.map((_, i) => sunflower(i, 0.55, f, f.t / 5)), f).forEach((p, i) => at.set(fans[i], { x: p.x, y: p.y - f.kick * 6, g: "fan" }));
      rest.forEach((c, i) => { const p = edgeAt((i + 0.5) / rest.length + f.t / 120, f); at.set(c, { x: p.x, y: p.y + Math.sin(f.t + i) * 3, g: "edge" }); });
      return list.map((c) => at.get(c)!);
    } },
  { id: "mosh", name: "Mosh pit", emote: "🤘", odds: (mood, love) => (mood === "calm" ? 0.5 : 2 + 3 * love),
    what: "A tight circle pit. On the beat, saucers rush at each other with the flyby's speed lines and crash: more often the louder the song. Likelier the more members love it.",
    layout: (list, f) => fit(list.map((_, i) => sunflower(i, 0.5, f, f.t / 3)), f),
    beat: rushes },
  { id: "orbit", name: "Orbit", emote: "🪐", odds: (mood) => (mood === "calm" ? 2 : 1),
    what: "One member, a lover first, holds the middle. The rest circle it in rings that turn opposite ways.",
    layout(list, f) {
      const hub = list.find((c) => f.lovers.has(c.idx)) ?? list[0], rest = list.filter((c) => c !== hub), pts: Pt[] = [{ x: f.cx, y: f.cy + Math.sin(f.t * 2) * 4 }];
      for (let i = 0, ring = 1; i < rest.length; ring++) {
        const R = ring * 1.15, cap = Math.min(rest.length - i, Math.floor((2 * Math.PI * R) / 1.2)), spin = (ring % 2 ? 1 : -1) * f.t * (0.5 / ring);
        for (let j = 0; j < cap; j++, i++) { const a = (2 * Math.PI * j) / cap + spin; pts.push({ x: f.cx + Math.cos(a) * R * f.gx, y: f.cy + Math.sin(a) * R * f.gy }); }
      }
      const at: Slot[] = fit(pts, f);
      at[0].g = "hub";
      return list.map((c) => at[c === hub ? 0 : rest.indexOf(c) + 1]);
    } },
  { id: "conga", name: "Conga", emote: "🐍", odds: () => 2,
    what: "One line, nose to tail, snaking round the room.",
    layout(list, f) {
      const A = f.b.w / 2 - f.gx * 0.6, B = f.b.h / 2 - f.gy * 0.6, cx = f.b.x + f.b.w / 2, cy = f.b.y + f.b.h / 2;
      const at = (u: number): Pt => ({ x: cx + A * Math.cos(u), y: cy + B * Math.sin(u) * (0.85 + 0.15 * Math.cos(3 * u)) });
      const N = 240, len = [0];
      for (let i = 1; i <= N; i++) { const p = at((2 * Math.PI * (i - 1)) / N), q = at((2 * Math.PI * i) / N); len.push(len[i - 1] + Math.hypot(q.x - p.x, q.y - p.y)); }
      const L = len[N], gap = Math.min(Math.max(f.gx, f.gy) * 1.05, L / list.length), lead = f.t * 60;
      return list.map((_, i) => {
        const s = (((lead - i * gap) % L) + L) % L;
        let k = 1;
        while (len[k] < s) k++;
        const u = ((2 * Math.PI) / N) * (k - 1 + (s - len[k - 1]) / (len[k] - len[k - 1] || 1)), p = at(u);
        return { x: p.x, y: p.y - (i % 2 === Math.floor(f.bt) % 2 ? f.kick * 6 : 0) };
      });
    } },
  { id: "flock", name: "V flock", emote: "🦆", odds: (mood) => (mood === "calm" ? 2 : 1),
    what: "A V like geese, swaying across the sky with a lover at the front. A narrow window flies several small Vs, one behind another.",
    layout(list, f) {
      const per = Math.max(1, Math.min(7, Math.floor((f.b.w - f.gx) / (2 * f.gx)))), size = 1 + 2 * per, vs = Math.ceil(list.length / size);
      const height = (vs - 1) * f.gy + per * 0.5 * f.gy, sway = Math.sin((f.t * 2 * Math.PI) / 16), tilt = -0.18 * Math.cos((f.t * 2 * Math.PI) / 16);
      const x0 = f.b.x + f.b.w / 2 + sway * Math.max(0, f.b.w / 2 - (per + 0.6) * f.gx), y0 = f.b.y + f.b.h / 2 - height / 2 + Math.sin((f.t * 2 * Math.PI) / 7) * f.gy * 0.2;
      return list.map((_, i) => {
        const m = i % size, k = Math.ceil(m / 2), side = m % 2 ? -1 : 1, ox = side * k * f.gx, oy = k * 0.5 * f.gy + Math.floor(i / size) * f.gy;
        return { x: x0 + ox * Math.cos(tilt) - oy * Math.sin(tilt), y: y0 + ox * Math.sin(tilt) + oy * Math.cos(tilt), g: i ? 0 : "tip" };
      });
    } },
];

export const patternById = (id: string): Pattern | undefined => PATTERNS.find((p) => p.id === id);

/** The pattern's order for a section: lovers first, then the rest, each shuffled the same way on every screen. */
export const orderFor = (list: readonly Craft[], section: number, lovers: ReadonlySet<number>, roll: Roll): Craft[] =>
  [...list].sort((a, b) => Number(lovers.has(b.idx)) - Number(lovers.has(a.idx)) || roll("order", section, a.idx) - roll("order", section, b.idx));

/**
 * Which slot each saucer takes, when a pattern or the room changes: the nearest free one, then
 * swaps that shorten the trip, so saucers do not have to fly through each other to get there.
 * A slot with a role, such as the orbit's hub or a fan's place in the middle, goes only to a
 * member the pattern gave that role.
 */
export function assign(list: Craft[], at: readonly Slot[]): void {
  const groups = new Map<string | number, number[]>(), d2 = (c: Pt, i: number) => (c.x - at[i].x) ** 2 + (c.y - at[i].y) ** 2;
  list.forEach((_, i) => groups.set(at[i].g ?? 0, [...(groups.get(at[i].g ?? 0) ?? []), i]));
  for (const ids of groups.values()) {
    const pairs = ids.flatMap((ci) => ids.map((si) => [d2(list[ci], si), ci, si] as const)).sort((p, q) => p[0] - q[0]), taken = new Set<number>(), placed = new Set<number>();
    for (const [, ci, si] of pairs) if (!placed.has(ci) && !taken.has(si)) { placed.add(ci); taken.add(si); list[ci].slot = si; }
    for (let pass = 0; pass < 4; pass++)
      for (const a of ids) for (const b of ids) {
        const p = list[a], q = list[b];
        if (d2(p, q.slot) + d2(q, p.slot) < d2(p, p.slot) + d2(q, q.slot)) [p.slot, q.slot] = [q.slot, p.slot];
      }
  }
}

interface Aim { x: number; y: number; vx: number; vy: number }

/** Where every saucer wants to be now, and how fast that place moves. */
function slots(crafts: readonly Craft[], w: World, now: number): Map<Craft, Aim> {
  const fm = w.form, list = orderFor(crafts.filter((c) => !c.hid && !c.dockTo && c.role !== "perform"), fm.section, fm.lovers, w.roll), out = new Map<Craft, Aim>();
  if (!list.length) return out;
  const f: Frame = { b: arena(w), cx: w.swarm.x, cy: w.swarm.y, gx: w.gx, gy: w.gy, t: now / 1000, bt: fm.bt, bar: fm.bar, energy: fm.energy, lovers: fm.lovers, kick: fm.kick };
  const ahead: Frame = { ...f, t: f.t + 0.05, bt: f.bt + 50 / fm.beatMs };
  const here = fm.pattern.layout(list, f), next = fm.pattern.layout(list, ahead), key = [fm.pattern.id, fm.section, f.b.w, ...list.map((c) => c.idx)].join();
  if (w.assigned !== key) { w.assigned = key; assign(list, here); }
  for (const c of list) out.set(c, { x: here[c.slot].x, y: here[c.slot].y, vx: (next[c.slot].x - here[c.slot].x) * 20, vy: (next[c.slot].y - here[c.slot].y) * 20 });
  return out;
}

/** Whether two saucers' footprints overlap by more than `slack` px each way. */
export const touching = (a: Craft, c: Craft, slack = 0): boolean =>
  Math.abs(c.x - a.x) < a.foot.hw + c.foot.hw - slack && Math.abs(c.y - a.y) < a.foot.hh + c.foot.hh - slack;

/** One frame of flight: every saucer steers to its slot, off the controls in `w.keep`, then the footprints
 * are parted. Kept off the controls, every slot lies in the open space, and a saucer in it stays there. */
export function step(crafts: Craft[], dt: number, now: number, w: World): void {
  dt = Math.min(dt, 0.05);
  const b = w.bounds, sw = w.swarm, f = 1 - Math.exp(-dt * 0.6);
  if (now > sw.until) pickCenter(w, now);
  sw.x += (sw.tx - sw.x) * f; sw.y += (sw.ty - sw.y) * f;
  const to = slots(crafts, w, now), flying = crafts.filter((c) => !c.hid), lanes = new Map<Craft, Rect>(), home = new Map<Craft, Rect>();
  for (const c of flying) {
    const r = w.offControls && w.open ? within(c.foot, w.open) : null;
    if (r) lanes.set(c, r);
    // A saucer comes home once its footprint reaches the open space, and stays there.
    if (r && inRect(c.x, c.y, r, c.foot.hw, c.foot.hh)) home.set(c, r);
  }
  for (const c of flying) {
    if (c.dockTo) {
      const d = c.dockTo, g = 1 - Math.exp(-dt * (c.docked ? 14 : 4));
      c.x += (d.x - c.x) * g; c.y += (d.y + c.dockDy - c.y) * g; c.vx = d.vx; c.vy = d.vy;
      continue;
    }
    let ax = 0, ay = 0;
    if (c.role === "perform") { ax = -c.vx * 5; ay = -c.vy * 5; }
    else if (c.rush && now < c.rush.until) {
      const r = c.rush.to, dx = r.x - c.x, dy = r.y - c.y, d = Math.hypot(dx, dy) || 1;
      c.vx = (dx / d) * RUSH_SPEED; c.vy = (dy / d) * RUSH_SPEED;
    } else if (c.dash && now < c.dash.until) { c.vx = c.dash.dir * 380; c.vy *= 0.95; }
    else {
      const s = to.get(c)!;
      let tx = s.x, ty = s.y;
      for (const k of w.keep) {
        const my = ty + c.foot.dy;
        if (!inRect(tx, my, k, c.foot.hw, c.foot.hh)) continue;
        const sides = [[tx - k.x + c.foot.hw, -1, 0], [k.x + k.w - tx + c.foot.hw, 1, 0], [my - k.y + c.foot.hh, 0, -1], [k.y + k.h - my + c.foot.hh, 0, 1]].sort((p, q) => p[0] - q[0]);
        tx += sides[0][1] * (sides[0][0] + 4); ty += sides[0][2] * (sides[0][0] + 4);
      }
      const r = lanes.get(c);
      if (r) { tx = Math.min(r.x + r.w, Math.max(r.x, tx)); ty = Math.min(r.y + r.h, Math.max(r.y, ty)); }
      const dx = tx - c.x, dy = ty - c.y, d = Math.hypot(dx, dy) || 1, speed = Math.min(MAX_SPEED, d * 1.6);
      ax = (s.vx + (dx / d) * speed - c.vx) * 3;
      ay = (s.vy + (dy / d) * speed - c.vy) * 3;
      for (const k of w.keep) {
        const ox = c.x - (k.x + k.w / 2), oy = c.y + c.foot.dy - (k.y + k.h / 2);
        const gx = Math.abs(ox) - k.w / 2 - (c.foot.hw - PAD), gy = Math.abs(oy) - k.h / 2 - (c.foot.hh - PAD);
        if (gx <= 0 && gy <= 0) { if (gx > gy) ax += Math.sign(ox) * 700; else ay += Math.sign(oy) * 700; continue; }
        const ex = Math.max(gx, 0) * Math.sign(ox), ey = Math.max(gy, 0) * Math.sign(oy), e = Math.hypot(ex, ey);
        if (e >= REACH) continue;
        const push = (1 - e / REACH) * 700;
        ax += (ex / e) * push; ay += (ey / e) * push;
      }
    }
    c.vx = (c.vx + ax * dt) * (1 - 0.4 * dt);
    c.vy = (c.vy + ay * dt) * (1 - 0.4 * dt);
    c.x += c.vx * dt; c.y += c.vy * dt;
    const turn = () => { if (c.dash) c.dash.dir *= -1; };
    const xin = c.foot.hw - PAD;
    if (c.x < b.x + xin) { c.x = b.x + xin; c.vx = Math.abs(c.vx) * 0.9 + 8; turn(); }
    if (c.x > b.x + b.w - xin) { c.x = b.x + b.w - xin; c.vx = -Math.abs(c.vx) * 0.9 - 8; turn(); }
    if (c.y < b.y - c.foot.top) { c.y = b.y - c.foot.top; c.vy = Math.abs(c.vy) * 0.9 + 6; }
    if (c.y > b.y + b.h - c.foot.bottom) { c.y = b.y + b.h - c.foot.bottom; c.vy = -Math.abs(c.vy) * 0.9 - 6; }
  }
  part(flying, dt, now, lanes);
  for (const [c, r] of home) hold(c, r);
}

export const CRASH_TOUCH_MS = 300;
const PASSES = 16;

/**
 * Keeps footprints apart. Performers and crew barely give way; a rushing pair, and a pair that
 * crashed under `CRASH_TOUCH_MS` ago, may touch. Two saucers whose `lanes` (where their middles may
 * go) are too short to stack them part side by side.
 */
export function part(crafts: readonly Craft[], dt: number, now: number, lanes?: ReadonlyMap<Craft, Rect>): void {
  const heavy = (c: Craft) => (c.role ? 0.1 : 1), soft = Math.min(1, dt * 10);
  for (let pass = 0; pass < PASSES; pass++) {
    let moved = false;
    for (let i = 0; i < crafts.length; i++)
      for (let j = i + 1; j < crafts.length; j++) {
        const a = crafts[i], c = crafts[j];
        if (a.dockTo === c || c.dockTo === a) continue;
        if ((a.rush && a.rush.to === c && now < a.rush.until) || (c.rush && c.rush.to === a && now < c.rush.until)) continue;
        if (now - a.crashAt < CRASH_TOUCH_MS && a.crashWith === c) continue;
        if (now - c.crashAt < CRASH_TOUCH_MS && c.crashWith === a) continue;
        const grow = (q: Craft) => (q.role === "perform" ? 1.4 : 1);
        const wx = a.foot.hw * grow(a) + c.foot.hw * grow(c), wy = a.foot.hh * grow(a) + c.foot.hh * grow(c);
        let dx = c.x - a.x;
        const dy = c.y - a.y;
        if (!dx && !dy) dx = a.idx < c.idx ? 1 : -1;
        const ox = wx - Math.abs(dx), oy = wy - Math.abs(dy);
        if (ox <= 0 || oy <= 0) continue;
        const la = lanes?.get(a), lc = lanes?.get(c), stack = !la || !lc || Math.max(la.y + la.h - lc.y, lc.y + lc.h - la.y) >= wy;
        const onX = ox / wx < oy / wy || !stack, over = onX ? ox : oy, hard = Math.max(0, over - 2 * PAD), move = hard + (over - hard) * soft;
        const ma = heavy(a) / (heavy(a) + heavy(c)), mc = 1 - ma, sx = onX ? Math.sign(dx) || 1 : 0, sy = onX ? 0 : Math.sign(dy) || 1;
        a.x -= sx * move * ma; a.y -= sy * move * ma; c.x += sx * move * mc; c.y += sy * move * mc;
        moved ||= hard > 0;
        const rel = (c.vx - a.vx) * sx + (c.vy - a.vy) * sy;
        if (rel < 0) { a.vx += rel * sx * ma * 1.6; a.vy += rel * sy * ma * 1.6; c.vx -= rel * sx * mc * 1.6; c.vy -= rel * sy * mc * 1.6; }
      }
    if (!moved) return;
  }
}

/** A rush that reaches its mark: both bounce off, wobble and see stars. Every screen agrees who rushed whom; where they meet is each screen's own. Returns the pairs that crashed. */
export function crashes(crafts: readonly Craft[], now: number): [Craft, Craft][] {
  const out: [Craft, Craft][] = [];
  for (const c of crafts) {
    const r = c.rush;
    if (!r) continue;
    if (now > r.until) { c.rush = null; continue; }
    if (!touching(c, r.to, 2 * PAD + 6)) continue;
    const dx = r.to.x - c.x, dy = r.to.y - c.y, d = Math.hypot(dx, dy) || 1;
    c.vx = (-dx / d) * 200; c.vy = (-dy / d) * 200 - 40; r.to.vx = (dx / d) * 240; r.to.vy = (dy / d) * 240 - 40;
    c.crashAt = r.to.crashAt = now; c.crashWith = r.to; r.to.crashWith = c;
    c.rush = null;
    out.push([c, r.to]);
  }
  return out;
}

/** How the sky moves. `fly`: saucers fly and dance. `park` ("Park the aliens"): each sits at its
 * parking spot and dances there, and a showpiece shows its still pose. `still` (reduced motion):
 * each sits there in a still pose. */
export type SkyMotion = "fly" | "park" | "still";
export const skyMotion = (reduce: boolean, park: boolean): SkyMotion => (reduce ? "still" : park ? "park" : "fly");

/** Drops whatever would carry a saucer away: its speed, dock, dash and rush. */
function settle(c: Craft): void {
  c.vx = c.vy = 0;
  c.dockTo = null;
  c.dash = null;
  c.rush = null;
}

/** Puts every saucer at its `parking` spot, at rest. One with no spot hides where it is. */
export function park(crafts: Craft[], w: ParkWorld): void {
  const spots = parking(crafts.map((c) => c.foot), w);
  crafts.forEach((c, i) => {
    const s = spots[i];
    c.hid = !s;
    if (s) { c.x = s.x; c.y = s.y; }
    settle(c);
  });
}

/** One frame of the sky. Flying, every saucer steps and the pairs that crashed come back. Parked or
 * still, no saucer moves from where `park` put it: any dock, dash or rush is dropped, and nothing crashes. */
export function advance(crafts: Craft[], dt: number, now: number, w: World, motion: SkyMotion): [Craft, Craft][] {
  if (motion === "fly") {
    step(crafts, dt, now, w);
    return crashes(crafts, now);
  }
  crafts.forEach(settle);
  return [];
}

/** What `parking` reads of the room. */
export type ParkWorld = Pick<World, "body" | "bounds" | "foot" | "gx" | "gy" | "sky" | "panels" | "offControls" | "open">;

/** Where saucers wait with reduced motion: open sky, lowest first, then a grid over the room's body. No two footprints overlap while there is room.
 * Kept off the controls, only the open space, lowest first: a saucer with no room there gets no spot. */
export function parking(feet: readonly Foot[], w: ParkWorld): (Pt | null)[] {
  if (w.offControls) return parkOpen(feet, w.open, w.gx / 4, w.gy / 4);
  const b = w.body, grid: Pt[] = [], out: Pt[] = [];
  for (let y = b.y + b.h - w.foot.bottom; y >= b.y - w.foot.top; y -= w.gy / 4)
    for (let x = b.x + w.gx / 2; x <= b.x + b.w - w.gx / 2; x += w.gx / 4) grid.push({ x, y });
  const sky = [...w.sky].sort((p, q) => q.y - p.y || p.x - q.x);
  feet.forEach((f, i) => {
    const free = (p: Pt) => p.x - f.hw + PAD >= w.bounds.x && p.x + f.hw - PAD <= w.bounds.x + w.bounds.w &&
      out.every((q, j) => Math.abs(q.x - p.x) >= f.hw + feet[j].hw || Math.abs(q.y - p.y) >= f.hh + feet[j].hh);
    const clear = (p: Pt) => !w.panels.some((q) => p.x + f.hw > q.x && p.x - f.hw < q.x + q.w && p.y + f.bottom > q.y && p.y + f.top < q.y + q.h);
    out.push(sky.find((p) => free(p) && clear(p)) ?? grid.find(free) ?? grid[i % grid.length] ?? { x: b.x + b.w / 2, y: b.y + b.h / 2 });
  });
  return out;
}

function parkOpen(feet: readonly Foot[], open: Rect | null, sx: number, sy: number): (Pt | null)[] {
  const placed: { p: Pt; f: Foot }[] = [];
  const steps = (from: number, span: number, by: number) => [...Array(Math.floor(span / by) + 1).keys()].map((i) => from + i * by).concat(span % by ? [from + span] : []);
  return feet.map((f) => {
    const r = open && within(f, open);
    if (!r) return null;
    for (const y of steps(r.y, r.h, sy).reverse())
      for (const x of steps(r.x, r.w, sx))
        if (placed.every((q) => Math.abs(q.p.x - x) >= f.hw + q.f.hw || Math.abs(q.p.y - y) >= f.hh + q.f.hh)) {
          placed.push({ p: { x, y }, f });
          return { x, y };
        }
    return null;
  });
}
