// Test helper, not a test: replays a fake canvas's recording at one point, as a canvas composites
// it, for the calls a test of the stage visuals' colors needs: `fillRect` with a color or a linear
// or concentric radial gradient, under `source-over`, `lighter` or `destination-out`, with
// `save`, `restore`, `translate` and `scale`. Any other drawing call throws, so a test cannot pass
// on a call it did not see. Node strips the types.
import type { Recording } from "./fake-canvas.test-util.ts";

/** A pixel as a canvas keeps it: red, green and blue from 0 to 255 already times the alpha, and the
 * alpha from 0 to 1. */
export type Px = [number, number, number, number];

const IGNORED = new Set(["addColorStop", "createLinearGradient", "createRadialGradient", "set fillStyle", "set globalCompositeOperation", "save", "restore", "translate", "scale", "fillRect"]);

function color(text: string): Px {
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(text);
  if (hex) {
    const h = hex[1].length === 3 ? [...hex[1]].map((c) => c + c).join("") : hex[1];
    return [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)).concat(1) as Px;
  }
  const m = /^rgba\(\s*([\d.]+),\s*([\d.]+),\s*([\d.]+),\s*([\d.]+)\s*\)$/.exec(text);
  if (!m) throw new Error(`not a color this reads: ${text}`);
  const a = Number(m[4]);
  return [Number(m[1]) * a, Number(m[2]) * a, Number(m[3]) * a, a];
}

/** The gradient's color at `t`, its stops blended premultiplied, as a canvas does. */
function stopAt(stops: [number, string][], t: number): Px {
  const s = stops.map(([o, c]) => [o, color(c)] as [number, Px]);
  if (t <= s[0][0]) return s[0][1];
  for (let i = 1; i < s.length; i++) {
    if (t <= s[i][0]) {
      const k = (t - s[i - 1][0]) / (s[i][0] - s[i - 1][0] || 1);
      return s[i][1].map((v, j) => s[i - 1][1][j] + (v - s[i - 1][1][j]) * k) as Px;
    }
  }
  return s[s.length - 1][1];
}

function paint(fill: unknown, x: number, y: number): Px {
  if (typeof fill === "string") return color(fill);
  const g = fill as { kind: string; made: number[]; stops: [number, string][] };
  if (g.kind === "createLinearGradient") {
    const [x0, y0, x1, y1] = g.made;
    const dx = x1 - x0;
    const dy = y1 - y0;
    return stopAt(g.stops, ((x - x0) * dx + (y - y0) * dy) / (dx * dx + dy * dy));
  }
  const [x0, y0, r0, x1, y1, r1] = g.made;
  if (x0 !== x1 || y0 !== y1) throw new Error("only concentric radial gradients");
  return stopAt(g.stops, (Math.hypot(x - x0, y - y0) - r0) / (r1 - r0));
}

/** What the recording leaves at (x, y), from a clear canvas. */
export function pixelAt(rec: Recording, x: number, y: number): Px {
  let px: Px = [0, 0, 0, 0];
  // `sx`, `sy`, `tx` and `ty` map what a call draws in onto the canvas, as the context's transform does.
  let state = { op: "source-over", fill: "#000" as unknown, sx: 1, sy: 1, tx: 0, ty: 0 };
  const saved: (typeof state)[] = [];
  for (const c of rec.calls) {
    if (!IGNORED.has(c.op)) throw new Error(`raster cannot draw ${c.op}`);
    if (c.op === "save") saved.push({ ...state });
    else if (c.op === "restore") state = saved.pop() ?? state;
    else if (c.op === "set fillStyle") state.fill = c.args[0];
    else if (c.op === "set globalCompositeOperation") state.op = c.args[0] as string;
    else if (c.op === "translate") {
      state.tx += state.sx * (c.args[0] as number);
      state.ty += state.sy * (c.args[1] as number);
    } else if (c.op === "scale") {
      state.sx *= c.args[0] as number;
      state.sy *= c.args[1] as number;
    } else if (c.op === "fillRect") {
      const [rx, ry, rw, rh] = c.args as number[];
      const ux = (x - state.tx) / state.sx;
      const uy = (y - state.ty) / state.sy;
      if (ux < Math.min(rx, rx + rw) || ux >= Math.max(rx, rx + rw) || uy < Math.min(ry, ry + rh) || uy >= Math.max(ry, ry + rh)) continue;
      const s = paint(state.fill, ux, uy);
      if (state.op === "source-over") px = px.map((v, i) => s[i] + v * (1 - s[3])) as Px;
      else if (state.op === "lighter") px = px.map((v, i) => Math.min(i === 3 ? 1 : 255, v + s[i])) as Px;
      else if (state.op === "destination-out") px = px.map((v) => v * (1 - s[3])) as Px;
      else throw new Error(`raster cannot composite ${state.op}`);
    }
  }
  return px;
}

/** `px` with `erase` of its alpha taken away, as `destination-out` does. */
export const erased = (px: Px, erase: number): Px => px.map((v) => v * (1 - erase)) as Px;

/** The color the page shows where the canvas pixel `px` lies over `ground`. */
export const over = (px: Px, ground: [number, number, number]) => ground.map((g, i) => Math.round(px[i] + g * (1 - px[3]))) as [number, number, number];
