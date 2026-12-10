// Aurora: bass, mid and treble fields of the cover's colors. The only visual that lights the whole
// card, down to the stage bar.

import { beatEnv, lighter, mixInto, rgba } from "./paint.ts";
import type { Box, Painter, Rgb } from "./paint.ts";

/** A field never gets flatter than this, in CSS px, however near the canvas's top or bottom it sits. */
const MIN_RY = 24;

/** A field of light `r` wide around (x, y). It is as tall as the canvas `view` has room for above
 * and below its center, and no taller than wide, so it ends in its own curve and never at the
 * canvas's straight top or bottom. */
function field(b: CanvasRenderingContext2D, view: Box, x: number, y: number, r: number, col: Rgb, a: number) {
  const ry = Math.min(r, Math.max(MIN_RY, Math.min(y - view.y, view.y + view.h - y)));
  b.save();
  b.translate(x, y);
  b.scale(1, ry / r);
  const gr = b.createRadialGradient(0, 0, 0, 0, 0, r);
  gr.addColorStop(0, rgba(col, a));
  gr.addColorStop(0.6, rgba(col, a * 0.35));
  gr.addColorStop(1, rgba(col, 0));
  b.fillStyle = gr;
  b.fillRect(-r, -r, 2 * r, 2 * r);
  b.restore();
}

export function aurora(): Painter {
  let drift = 0;
  let shimmer = 0;
  const mid: Rgb = [0, 0, 0];

  return {
    draw(b, _front, g, L) {
      const c = g.colors;
      const { w: W, h: H } = g;
      const flash = L.still ? 0 : beatEnv(L, 0.25);
      const moves = !L.still && L.sounding;
      if (moves) {
        drift += L.dt * (0.12 + 0.8 * L.mid);
        shimmer += L.dt * (1 + 6 * L.high);
      }
      const k = c.dark ? 1 : 0.7;
      lighter(b, c);
      const c1 = L.sounding ? c.c1 : c.gray;
      const c2 = L.sounding ? c.c2 : c.gray;
      field(b, g.view, g.cx + 10, g.cy + 24, 130 + 120 * L.bass + 30 * flash, c1, k * (0.18 + 0.5 * L.bass + 0.25 * flash));
      field(b, g.view, W * (0.55 + 0.17 * Math.sin(drift)), g.rowY + g.rowH * (0.5 + 0.25 * Math.sin(drift * 1.7)), 140 + 80 * L.mid, mixInto(mid, c1, c2, 0.5), k * (0.12 + 0.42 * L.mid));
      field(b, g.view, W * 0.86 + 8 * Math.sin(shimmer), H * 0.18 + 6 * Math.cos(shimmer * 1.3), 100 + 70 * L.high, c2, k * (0.1 + 0.5 * L.high * (0.8 + 0.2 * Math.sin(shimmer * 2.3))));
      return moves || flash > 0;
    },
  };
}
