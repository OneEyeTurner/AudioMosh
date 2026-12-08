// Halo: a ring hugs the cover and bulges with the spectrum, bass at the bottom and treble at the
// top, mirrored left and right. A glow behind the cover breathes with the bass. Each beat bumps the
// cover and sends a ripple outward, and a faint echo holds the last peaks. Ported from the
// prototype's `halo`.

import { TAU, WHITE, bandAt, beatEnv, clamp, clipAbove, closedPath, copyRgb, glowAt, lighter, mixInto, rgba, squircleR } from "./paint.ts";
import type { Painter, Rgb } from "./paint.ts";

/** Points on the ring. */
const K = 120;
/** Points on a ripple. */
const RIPPLE_K = 48;
const RIPPLE_S = 0.6;
/** How far the cover grows on a beat at full strength. */
const THUMP = 0.03;
/** The echo of the peaks falls this fast, in px a second. */
const ECHO_FALL = 26;
/** The neon edge: wide and dim under narrow and bright, as (width, opacity). */
const EDGE_DARK: readonly (readonly [number, number])[] = [[9, 0.12], [5, 0.22], [2, 1]];
const EDGE_LIGHT: readonly (readonly [number, number])[] = [[7, 0.12], [2.2, 1]];

export function halo(): Painter {
  const echo = new Float32Array(K);
  const ring = new Float32Array(K * 2);
  const echoRing = new Float32Array(K * 2);
  const ripple = new Float32Array(RIPPLE_K * 2);
  const col1: Rgb = [0, 0, 0];
  const col2: Rgb = [0, 0, 0];
  const mix: Rgb = [0, 0, 0];
  let wobble = 0;
  let thump = 1;

  return {
    draw(b, _front, g, L) {
      clipAbove(b, g);
      const c = g.colors;
      const { cx, cy } = g;
      const R = g.coverS / 2 + 4;
      const p = g.hasCover ? 5 : 2;
      const bump = L.still ? 0 : beatEnv(L, 0.18);
      const moves = !L.still && L.sounding;
      if (moves) wobble += L.dt * 0.8;
      let moving = moves || bump > 0;
      lighter(b, c);
      glowAt(b, c.c1, c.c2, cx, cy, R * 0.4, R + 26 + 46 * L.bass + 18 * bump, (c.dark ? 0.3 : 0.22) + (c.dark ? 0.5 : 0.35) * L.bass);
      for (let k = 0; k < K; k++) {
        const th = (k / K) * TAU;
        const u = Math.acos(clamp(Math.sin(th), -1, 1)) / Math.PI;
        const d = 3 + 14 * Math.pow(bandAt(L.lv, u), 1.2) + (L.still ? 0 : 1.2 * Math.sin(3 * th + wobble) * (0.2 + L.loud));
        echo[k] = L.still ? d + 5 : Math.max(d, echo[k] - L.dt * ECHO_FALL);
        if (!L.still && echo[k] > d + 0.01) moving = true;
        const r0 = squircleR(th, R, p);
        const cos = Math.cos(th);
        const sin = Math.sin(th);
        ring[k * 2] = cx + cos * (r0 + d);
        ring[k * 2 + 1] = cy + sin * (r0 + d);
        echoRing[k * 2] = cx + cos * (r0 + echo[k]);
        echoRing[k * 2 + 1] = cy + sin * (r0 + echo[k]);
      }
      copyRgb(col1, L.sounding ? c.c1 : c.gray);
      copyRgb(col2, L.sounding ? c.c2 : c.gray);
      closedPath(b, echoRing, K);
      b.lineWidth = 1;
      b.strokeStyle = rgba(col2, c.dark ? 0.35 : 0.45);
      b.stroke();
      // A faint wash out to the curve, then the curve itself as a neon line.
      closedPath(b, ring, K);
      b.fillStyle = rgba(mixInto(mix, col1, col2, 0.5), c.dark ? 0.16 + 0.2 * L.bass : 0.14 + 0.16 * L.bass);
      b.fill();
      const edge = b.createLinearGradient(cx, cy + R + 30, cx, cy - R - 30);
      edge.addColorStop(0, rgba(col1, 1));
      edge.addColorStop(1, rgba(col2, 1));
      b.strokeStyle = edge;
      b.lineJoin = "round";
      for (const [w, a] of c.dark ? EDGE_DARK : EDGE_LIGHT) {
        b.globalAlpha = a;
        b.lineWidth = w;
        b.stroke();
      }
      b.globalAlpha = 1;
      if (c.dark) {
        b.lineWidth = 0.8;
        b.strokeStyle = rgba(WHITE, 0.55);
        b.stroke();
      }
      if (!L.still) {
        for (let i = 0; i < L.beats.length; i++) {
          const bt = L.beats[i];
          const a = (L.t - bt.at) / RIPPLE_S;
          if (a < 0 || a >= 1) continue;
          moving = true;
          const rr = R + 10 + 46 * (1 - (1 - a) ** 2);
          for (let k = 0; k < RIPPLE_K; k++) {
            const th = (k / RIPPLE_K) * TAU;
            const r0 = squircleR(th, rr, p);
            ripple[k * 2] = cx + Math.cos(th) * r0;
            ripple[k * 2 + 1] = cy + Math.sin(th) * r0;
          }
          closedPath(b, ripple, RIPPLE_K);
          b.lineWidth = 0.5 + 2 * (1 - a);
          b.strokeStyle = rgba(mixInto(mix, col1, col2, a), (1 - a) ** 2 * 0.7 * bt.s);
          b.stroke();
        }
      }
      thump = 1 + THUMP * bump;
      return moving;
    },
    get thump() {
      return thump;
    },
  };
}
