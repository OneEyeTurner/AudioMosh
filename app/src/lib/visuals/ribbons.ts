// Ribbons: four sine ribbons flow out from behind the cover, the thick low one on the bass and the
// thin fast one on the treble.

import { TAU, clipAbove, copyRgb, lighter, mixInto, rgba, smoothstep } from "./paint.ts";
import type { Painter, Rgb } from "./paint.ts";

interface Ribbon {
  /** The wavelength, in px. */
  wl: number;
  /** How fast it flows. */
  sp: number;
  /** How thick it is at its fullest. */
  th: number;
  /** Where it sits between the cover's two colors, 0 to 1. */
  t: number;
}
const RIBBONS: readonly Ribbon[] = [
  { wl: 300, sp: 0.7, th: 11, t: 0 },
  { wl: 190, sp: 1.0, th: 7, t: 0.35 },
  { wl: 128, sp: 1.4, th: 4.5, t: 0.7 },
  { wl: 82, sp: 2.0, th: 2.5, t: 1 },
];
/** Each ribbon's level: bass and its neighbor, the low mids, a mid, the treble. */
const level = (i: number, lv: ArrayLike<number>) => (i === 0 ? Math.max(lv[0], lv[1]) : i === 1 ? (lv[2] + lv[3]) / 2 : i === 2 ? lv[4] : (lv[5] + lv[6]) / 2);

/** px between the points of a ribbon. */
const STEP = 5;
/** How long a swell runs down the ribbons, and how fast it travels. */
const SWELL_S = 1.2;
const SWELL_PX_S = 420;
const MAX_BEATS = 40;

export function ribbons(): Painter {
  const phase = [0, 1.3, 2.1, 0.7];
  const swellX = new Float64Array(MAX_BEATS);
  const swellA = new Float64Array(MAX_BEATS);
  let top = new Float32Array(0);
  let bot = new Float32Array(0);
  const base: Rgb = [0, 0, 0];
  const tail: Rgb = [0, 0, 0];

  return {
    draw(b, _front, g, L) {
      clipAbove(b, g);
      const c = g.colors;
      // The ribbons run to the canvas's right edge, past the card's: they leave the window there, or
      // end in the canvas's own fade.
      const R = g.view.x + g.view.w;
      const cy = g.rowY + g.rowH - 27;
      const n = Math.floor((R + 8) / STEP) + 1;
      if (top.length < n * 2) {
        top = new Float32Array(n * 2);
        bot = new Float32Array(n * 2);
      }
      let swells = 0;
      if (!L.still) {
        for (let i = 0; i < L.beats.length && swells < MAX_BEATS; i++) {
          const age = L.t - L.beats[i].at;
          if (age < 0 || age >= SWELL_S) continue;
          swellX[swells] = g.coverX + g.coverS + SWELL_PX_S * age;
          swellA[swells++] = L.beats[i].s * 16 * Math.exp(-age / 0.6);
        }
      }
      const moves = !L.still && L.sounding;
      lighter(b, c);
      for (let i = 0; i < RIBBONS.length; i++) {
        const r = RIBBONS[i];
        const lv = level(i, L.lv);
        if (moves) phase[i] += L.dt * r.sp * (0.5 + 2.2 * L.loud);
        const amp = 3 + 22 * Math.pow(lv, 1.2);
        const ph = phase[i];
        for (let k = 0; k < n; k++) {
          const x = -4 + k * STEP;
          const e = smoothstep(g.coverX + 20, g.coverX + g.coverS + 30, x) * smoothstep(R + 2, R - 70, x) * 0.85 + 0.15 * smoothstep(-4, 40, x);
          let y = Math.sin((TAU * x) / r.wl - ph) * 0.72 + Math.sin((TAU * x) / (r.wl * 0.53) + ph * 1.3 + i) * 0.28;
          y = cy + (i - 1.5) * 3 + amp * e * y;
          for (let s = 0; s < swells; s++) {
            const d = (x - swellX[s]) / 36;
            y += (i % 2 ? -1 : 1) * swellA[s] * Math.exp(-d * d) * e;
          }
          const th = r.th * (0.35 + lv) * (0.6 + 0.4 * Math.sin((TAU * x) / (r.wl * 1.7) + ph * 0.7)) * (0.3 + 0.7 * e);
          top[k * 2] = bot[k * 2] = x;
          top[k * 2 + 1] = y - th / 2;
          bot[k * 2 + 1] = y + th / 2;
        }
        if (L.sounding) mixInto(base, c.c1, c.c2, r.t);
        else copyRgb(base, c.gray);
        mixInto(tail, base, L.sounding ? c.c2 : c.gray, 0.4);
        const fill = b.createLinearGradient(0, 0, R, 0);
        fill.addColorStop(0, rgba(base, 0));
        fill.addColorStop(0.18, rgba(base, c.dark ? 0.8 : 0.7));
        fill.addColorStop(0.75, rgba(tail, c.dark ? 0.75 : 0.65));
        fill.addColorStop(1, rgba(base, 0.05));
        b.beginPath();
        b.moveTo(top[0], top[1]);
        for (let k = 1; k < n; k++) b.lineTo(top[k * 2], top[k * 2 + 1]);
        for (let k = n - 1; k >= 0; k--) b.lineTo(bot[k * 2], bot[k * 2 + 1]);
        b.closePath();
        b.fillStyle = fill;
        b.fill();
      }
      return moves || swells > 0;
    },
  };
}
