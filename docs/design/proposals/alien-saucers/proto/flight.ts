// How the saucers fly: one pure step per animation frame. No DOM, no clock: the caller passes the
// world it measured, the time and a random source, so the same inputs give the same flight. Every
// member's app runs it for every saucer from the room's member list alone; no position travels.

export interface Rect { x: number; y: number; w: number; h: number }
export interface Point { x: number; y: number }

/** Where saucers may fly. `overlay` crosses everything, click-through; `behind` passes behind the
 * panels and steers to the open sky between them; `band` keeps to a strip above the panels. */
export type Airspace = "overlay" | "behind" | "band";

export interface World {
  /** The box a saucer's centre stays in. */
  bounds: Rect;
  /** The room's panels, which `behind` steers around. */
  panels: Rect[];
  /** Points of open sky, from `openSky`. */
  sky: Point[];
  airspace: Airspace;
  /** How many saucers share the band. */
  lanes: number;
}

export interface Craft {
  x: number; y: number; vx: number; vy: number;
  /** Collision radius. */
  r: number;
  /** Staggers everything this saucer does, so no two move in step. */
  seed: number;
  /** Where it drifts to next, and when it picks another place. */
  tx: number; ty: number; until: number;
  /** Its stretch of the band, 0 at the left edge to 1 at the right: the member's place in the
   * member list, so saucers keep their order and never bunch. */
  lane: number;
}

const MAX_SPEED = 70; // px/s while drifting
const MARGIN = 10;
/** The band's lanes stay this far from the window's sides, so the name tags do too. */
const EDGE = 24;

/** Points on a grid of `cell` px inside `bounds` that no panel covers, a margin kept. */
export function openSky(bounds: Rect, panels: Rect[], r: number, cell = 24): Point[] {
  const out: Point[] = [];
  for (let y = bounds.y + r; y <= bounds.y + bounds.h - r; y += cell)
    for (let x = bounds.x + r; x <= bounds.x + bounds.w - r; x += cell)
      if (!panels.some((p) => x > p.x - r * 0.6 - MARGIN && x < p.x + p.w + r * 0.6 + MARGIN && y > p.y - r * 0.5 - MARGIN && y < p.y + p.h + r * 0.5 + MARGIN)) out.push({ x, y });
  return out;
}

/** How much of `bounds` is open sky, from 0 to 1. */
export const skyShare = (bounds: Rect, sky: Point[], cell = 24) => Math.min(1, (sky.length * cell * cell) / Math.max(1, bounds.w * bounds.h));

/** Whether the band's lanes are narrower than a saucer, so saucers keep to two staggered rows. */
const twoRows = (w: World, r: number) => (w.bounds.w - 2 * EDGE) / Math.max(1, w.lanes) < r * 2;
/** The middle of a lane's row: odd lanes take the lower row when there are two. */
function rowY(w: World, lane: number, r: number) {
  const b = w.bounds;
  if (!twoRows(w, r)) return b.y + b.h / 2;
  return b.y + b.h * (Math.round(lane * w.lanes - 0.5) % 2 ? 0.62 : 0.38);
}

function target(c: Craft, w: World, now: number, rand: () => number) {
  const b = w.bounds;
  const pool = w.airspace === "behind" && w.sky.length ? w.sky : null;
  if (pool) {
    const p = pool[Math.floor(rand() * pool.length)];
    c.tx = p.x; c.ty = p.y;
  } else if (w.airspace === "band") {
    const width = (b.w - 2 * EDGE) / Math.max(1, w.lanes);
    c.tx = b.x + EDGE + c.lane * (b.w - 2 * EDGE) + (rand() - 0.5) * Math.max(0, width - 2 * c.r);
    c.ty = twoRows(w, c.r) ? rowY(w, c.lane, c.r) + (rand() - 0.5) * b.h * 0.12 : b.y + c.r * 0.7 + rand() * Math.max(1, b.h - 1.4 * c.r);
  } else {
    c.tx = b.x + c.r + rand() * Math.max(1, b.w - 2 * c.r);
    c.ty = b.y + c.r + rand() * Math.max(1, b.h - 2 * c.r);
  }
  c.until = now + 5000 + rand() * 7000;
}

/** Moves every craft by `dt` seconds: drift towards its spot, keep clear of panels (`behind`),
 * bounce off the bounds and off each other. */
export function step(crafts: Craft[], dt: number, now: number, w: World, rand: () => number): void {
  dt = Math.min(dt, 0.05);
  const b = w.bounds;
  for (const c of crafts) {
    if (now > c.until || Math.hypot(c.tx - c.x, c.ty - c.y) < 16) target(c, w, now, rand);
    // Seek the spot, slowing as it nears.
    const dx = c.tx - c.x, dy = c.ty - c.y, d = Math.hypot(dx, dy) || 1;
    const speed = MAX_SPEED * Math.min(1, d / 120);
    let ax = ((dx / d) * speed - c.vx) * 0.8;
    let ay = ((dy / d) * speed - c.vy) * 0.8;
    // A lazy wander, different for each saucer.
    ax += Math.sin(now / 1700 + c.seed * 2.3) * 14;
    ay += Math.cos(now / 2100 + c.seed * 1.7) * 10;
    // Behind the panels: an open-sky saucer is pushed back out of a panel it drifts into.
    if (w.airspace === "behind") {
      for (const p of w.panels) {
        const nx = Math.max(p.x, Math.min(c.x, p.x + p.w)), ny = Math.max(p.y, Math.min(c.y, p.y + p.h));
        let ex = c.x - nx, ey = c.y - ny;
        let e = Math.hypot(ex, ey);
        const reach = c.r * 0.6 + MARGIN;
        if (e >= reach) continue;
        if (e === 0) {
          // Inside: leave by the nearest edge.
          const edges = [c.x - p.x, p.x + p.w - c.x, c.y - p.y, p.y + p.h - c.y];
          const i = edges.indexOf(Math.min(...edges));
          [ex, ey] = [[-1, 0], [1, 0], [0, -1], [0, 1]][i];
          e = 1;
          ax += ex * 90; ay += ey * 90;
          continue;
        }
        const push = (1 - e / reach) * 260;
        ax += (ex / e) * push; ay += (ey / e) * push;
      }
    }
    c.vx += ax * dt; c.vy += ay * dt;
    c.vx *= 1 - 0.4 * dt; c.vy *= 1 - 0.4 * dt;
    c.x += c.vx * dt; c.y += c.vy * dt;
    // The bounds: bounce.
    if (c.x < b.x + c.r) { c.x = b.x + c.r; c.vx = Math.abs(c.vx) * 0.9 + 8; }
    if (c.x > b.x + b.w - c.r) { c.x = b.x + b.w - c.r; c.vx = -Math.abs(c.vx) * 0.9 - 8; }
    if (c.y < b.y + c.r * 0.7) { c.y = b.y + c.r * 0.7; c.vy = Math.abs(c.vy) * 0.9 + 6; }
    if (c.y > b.y + b.h - c.r * 0.7) { c.y = b.y + b.h - c.r * 0.7; c.vy = -Math.abs(c.vy) * 0.9 - 6; }
  }
  // Each other: part them and swap their speeds along the line between them. In the band a saucer
  // needs its full width to pass another, so none sits on top of its neighbour.
  const sy = w.airspace === "band" && !(crafts.length && twoRows(w, crafts[0].r)) ? 1 : 1.4;
  for (let i = 0; i < crafts.length; i++)
    for (let j = i + 1; j < crafts.length; j++) {
      const a = crafts[i], c = crafts[j];
      const dx = c.x - a.x, dy = (c.y - a.y) * sy, d = Math.hypot(dx, dy), min = a.r + c.r;
      if (d >= min || d === 0) continue;
      const nx = dx / d, ny = dy / d, over = (min - d) / 2;
      a.x -= nx * over; a.y -= (ny * over) / sy; c.x += nx * over; c.y += (ny * over) / sy;
      const rel = (c.vx - a.vx) * nx + (c.vy - a.vy) * ny;
      if (rel < 0) {
        a.vx += rel * nx * 0.95; a.vy += rel * ny * 0.95; c.vx -= rel * nx * 0.95; c.vy -= rel * ny * 0.95;
      }
    }
}

/** Where the saucers wait in the band when motion is reduced: each at the middle of its lane, in
 * one row, or in two staggered rows when the lanes are narrower than a saucer. */
export function bandParking(n: number, w: World, r: number): Point[] {
  const b = w.bounds;
  return Array.from({ length: n }, (_, i) => {
    const lane = (i + 0.5) / n;
    return { x: b.x + EDGE + lane * (b.w - 2 * EDGE), y: rowY({ ...w, lanes: n }, lane, r) };
  });
}

/** Where the saucers wait when motion is reduced: in a row, in open sky where there is some. */
export function parking(n: number, w: World, r: number): Point[] {
  const gap = r * 2.3;
  const b = w.bounds;
  const pool = [...w.sky].sort((p, q) => q.y - p.y || p.x - q.x);
  const out: Point[] = [];
  for (const p of pool) {
    if (out.length === n) break;
    if (out.every((q) => Math.abs(q.x - p.x) >= gap || Math.abs(q.y - p.y) >= gap * 0.9)) out.push(p);
  }
  // What did not fit lines up along the bottom of the bounds, then the rows above it.
  const perRow = Math.max(1, Math.floor((b.w - r) / gap));
  for (let i = 0; out.length < n; i++) {
    const row = Math.floor(i / perRow), col = i % perRow;
    out.push({ x: b.x + r + col * gap, y: b.y + b.h - r * 0.8 - row * gap * 0.9 });
  }
  return out;
}
