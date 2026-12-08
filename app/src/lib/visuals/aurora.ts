// Aurora: three soft fields of the cover's colors light the card from behind: a big one at the
// cover that swells with the bass, one that drifts across with the mids, and one in the corner that
// shimmers with the treble. A beat brightens the bass field for a moment. The calmest of the
// visuals, and the only one that lights the whole card, down to the stage bar. Ported from the
// prototype's `aurora`.

import { beatEnv, lighter, mixInto, rgba } from "./paint.ts";
import type { Painter, Rgb } from "./paint.ts";

/** One soft field of `col` at opacity `a` around `x`, `y`, over the whole card. */
function field(b: CanvasRenderingContext2D, W: number, H: number, x: number, y: number, r: number, col: Rgb, a: number) {
  const gr = b.createRadialGradient(x, y, 0, x, y, r);
  gr.addColorStop(0, rgba(col, a));
  gr.addColorStop(0.6, rgba(col, a * 0.35));
  gr.addColorStop(1, rgba(col, 0));
  b.fillStyle = gr;
  b.fillRect(0, 0, W, H);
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
      field(b, W, H, g.cx + 10, g.cy + 24, 130 + 120 * L.bass + 30 * flash, c1, k * (0.18 + 0.5 * L.bass + 0.25 * flash));
      field(b, W, H, W * (0.55 + 0.17 * Math.sin(drift)), g.rowY + g.rowH * (0.5 + 0.25 * Math.sin(drift * 1.7)), 140 + 80 * L.mid, mixInto(mid, c1, c2, 0.5), k * (0.12 + 0.42 * L.mid));
      field(b, W, H, W * 0.86 + 8 * Math.sin(shimmer), H * 0.18 + 6 * Math.cos(shimmer * 1.3), 100 + 70 * L.high, c2, k * (0.1 + 0.5 * L.high * (0.8 + 0.2 * Math.sin(shimmer * 2.3))));
      return moves || flash > 0;
    },
  };
}
