// Moons: each band is a moon on its own tilted orbit around the cover, bass closest. A louder band
// makes its moon bigger, brighter and faster, so the song's balance shows as motion. Moons pass
// behind the cover and in front of it, but never in front of the text. A beat makes every moon
// flash. Ported from the prototype's `moons`.

import { BANDS, TAU, WHITE, beatEnv, clipAbove, copyRgb, glowAt, lighter, mixInto, rgba, rng } from "./paint.ts";
import type { Painter, Rgb } from "./paint.ts";

const TILT = -0.22;
const COS = Math.cos(TILT);
const SIN = Math.sin(TILT);
/** Points on the half of an orbit that a stroke draws. */
const ORBIT_K = 40;
/** The moon and the dots it trails behind it. */
const TRAIL = 12;

/** Puts the point of a tilted orbit around (`cx`, `cy`), of radii `rx` and `ry`, at angle `a` in `out`. */
function place(out: number[], cx: number, cy: number, rx: number, ry: number, a: number) {
  const x = rx * Math.cos(a);
  const y = ry * Math.sin(a);
  out[0] = cx + x * COS - y * SIN;
  out[1] = cy + x * SIN + y * COS;
}

/** Strokes the half of an orbit that starts at angle `a0`. */
function strokeHalf(ctx: CanvasRenderingContext2D, out: number[], cx: number, cy: number, rx: number, ry: number, a0: number, style: string) {
  ctx.beginPath();
  for (let k = 0; k <= ORBIT_K; k++) {
    place(out, cx, cy, rx, ry, a0 + (k / ORBIT_K) * Math.PI);
    if (k) ctx.lineTo(out[0], out[1]);
    else ctx.moveTo(out[0], out[1]);
  }
  ctx.lineWidth = 1;
  ctx.strokeStyle = style;
  ctx.stroke();
}

export function moons(): Painter {
  const r = rng(11);
  const angle = Float64Array.from({ length: BANDS }, () => r() * TAU);
  const col: Rgb = [0, 0, 0];
  const core: Rgb = [0, 0, 0];
  const at = [0, 0];

  return {
    draw(b, f, g, L) {
      clipAbove(b, g);
      const c = g.colors;
      const { cx, cy } = g;
      // Only the cover's box takes color on the front canvas.
      f.beginPath();
      if (typeof f.roundRect === "function") f.roundRect(g.coverX - 2, g.coverY - 2, g.coverS + 4, g.coverS + 4, 16);
      else f.rect(g.coverX - 2, g.coverY - 2, g.coverS + 4, g.coverS + 4);
      f.clip();
      const flash = L.still ? 0 : beatEnv(L, 0.16);
      const moves = !L.still && L.sounding;
      for (let i = 0; i < BANDS; i++) {
        const lvl = L.lv[i];
        const rx = g.coverS / 2 + 18 + i * 10.5;
        const ry = rx * 0.33;
        if (moves) angle[i] += L.dt * (0.22 + 0.06 * i) * (0.4 + 2.4 * lvl);
        if (L.sounding) mixInto(col, c.c1, c.c2, i / 6);
        else copyRgb(col, c.gray);
        // The orbit: its far half behind the cover, its near half behind it and in front of it.
        const line = rgba(col, (c.dark ? 0.1 : 0.14) + 0.22 * lvl + 0.15 * flash);
        strokeHalf(b, at, cx, cy, rx, ry, Math.PI, line);
        strokeHalf(b, at, cx, cy, rx, ry, 0, line);
        strokeHalf(f, at, cx, cy, rx, ry, 0, line);
        const a = angle[i];
        for (let j = TRAIL; j >= 0; j--) {
          const aj = a - j * 0.055;
          place(at, cx, cy, rx, ry, aj);
          const x = at[0];
          const y = at[1];
          const inFront = Math.sin(aj) > 0 && Math.abs(x - cx) < g.coverS / 2 + 4 && Math.abs(y - cy) < g.coverS / 2 + 4;
          const ctx = inFront ? f : b;
          const rad = (2.6 + 7 * lvl + 3 * flash) * (j ? (1 - j / (TRAIL + 1)) * 0.6 : 1);
          if (j === 0) {
            lighter(ctx, c);
            glowAt(ctx, col, col, x, y, 0, rad * 3.2, (c.dark ? 0.35 : 0.25) * (0.3 + lvl + flash));
            ctx.globalCompositeOperation = "source-over";
          }
          ctx.beginPath();
          ctx.arc(x, y, Math.max(0.4, rad), 0, TAU);
          ctx.fillStyle = j ? rgba(col, (1 - j / (TRAIL + 1)) * 0.35 * (0.3 + lvl)) : rgba(mixInto(core, col, WHITE, c.dark ? 0.25 : 0), 1);
          ctx.fill();
        }
      }
      return moves || flash > 0;
    },
  };
}
