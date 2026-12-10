// River: the last six seconds of the song flow right out of the cover, bass in the middle, treble at
// the edges. The history is a ring of samples, never reallocated for a card of the same width.

import { WHITE, clamp, clipAbove, copyRgb, mixInto, rgba } from "./paint.ts";
import type { Beat, Painter, Rgb } from "./paint.ts";

/** How fast the river flows, in px a second, and how many samples a second it takes. */
const SPEED = 55;
const HZ = 30;
/** A layer's width in px for a level of 1, bass first: the bass is the core, the treble the whole river. */
const SPREAD = [26, 15, 9] as const;
/** The layers, outside in: the band, how opaque. */
const LAYERS = [
  { band: 2, alpha: 0.4 },
  { band: 1, alpha: 0.55 },
  { band: 0, alpha: 0.85 },
] as const;
/** A sample this quiet, in all three, is flat. */
const FLAT = 0.002;

/** Where sample `i` sits: the river starts at `x0` and flows right, shifted by `sub` samples. */
const xAt = (i: number, x0: number, sub: number) => x0 + ((i + sub) * SPEED) / HZ;

export function river(): Painter {
  // `ring[3 * slot + band]`; sample 0 is the newest, at `head`.
  let ring = new Float32Array(0);
  let cap = 0;
  let head = 0;
  let len = 0;
  let acc = 0;
  /** The newest samples in a row that are flat. The river is flat when they are all of it. */
  let flat = 0;
  let seen = 0;
  let stillN = 0;
  const lines: Beat[] = [];
  const col: Rgb = [0, 0, 0];

  const slot = (i: number) => ((head + i) % cap) * 3;
  const grow = (n: number) => {
    if (n <= cap) return;
    const next = new Float32Array((n + 32) * 3);
    for (let i = 0; i < len; i++) next.set(ring.subarray(slot(i), slot(i) + 3), i * 3);
    ring = next;
    cap = n + 32;
    head = 0;
  };
  const push = (bass: number, midL: number, high: number) => {
    head = (head + cap - 1) % cap;
    ring[head * 3] = bass;
    ring[head * 3 + 1] = midL;
    ring[head * 3 + 2] = high;
    len = Math.min(cap, len + 1);
    flat = bass < FLAT && midL < FLAT && high < FLAT ? flat + 1 : 0;
  };
  /** The river's width at sample `i` out to layer `outer`: a pixel for each layer and its spread. */
  const width = (i: number, outer: number) => {
    let s = 0;
    for (let band = 0; band <= outer; band++) s += 1 + SPREAD[band] * ring[slot(i) + band];
    return s;
  };

  return {
    draw(b, _front, g, L) {
      clipAbove(b, g);
      const c = g.colors;
      // The river flows to the canvas's right edge, past the card's: it leaves the window there, or
      // ends in the canvas's own fade.
      const R = g.view.x + g.view.w;
      const x0 = g.hasCover ? g.cx : g.pad;
      const cy = g.rowY + g.rowH - 27;
      const n = Math.max(2, Math.ceil(((R - x0) / SPEED) * HZ) + 2);
      grow(n);
      if (L.still) {
        // A gentle fixed hill, rebuilt only when the card changes width.
        if (stillN !== n) {
          len = 0;
          for (let i = n - 1; i >= 0; i--) {
            const t = i / HZ;
            push(0.45 + 0.25 * Math.sin(t * 1.7) * Math.sin(t * 0.5), 0.4 + 0.15 * Math.sin(t * 2.3 + 1), 0.3 + 0.12 * Math.sin(t * 3.1 + 2));
          }
          stillN = n;
        }
      } else {
        // A river that has flowed flat is the same picture however long it flows on.
        if (L.sounding || flat < len) {
          acc += L.dt;
          while (acc >= 1 / HZ) {
            acc -= 1 / HZ;
            push(L.bass, L.mid, L.high);
          }
        }
        len = Math.min(len, n);
        for (let i = 0; i < L.beats.length; i++) {
          const bt = L.beats[i];
          if (bt.at <= seen) continue;
          seen = bt.at;
          lines.push(bt);
        }
        let kept = 0;
        for (let i = 0; i < lines.length; i++) if ((L.t - lines[i].at) * SPEED < R) lines[kept++] = lines[i];
        lines.length = kept;
      }
      const sub = L.still ? 0 : acc * HZ;
      for (const { band, alpha } of LAYERS) {
        if (L.sounding) {
          if (band === 2) copyRgb(col, c.c2);
          else if (band === 1) mixInto(col, c.c1, c.c2, 0.5);
          else copyRgb(col, c.c1);
        } else copyRgb(col, c.gray);
        const fade = b.createLinearGradient(x0, 0, R, 0);
        fade.addColorStop(0, rgba(col, 0));
        fade.addColorStop(0.04, rgba(col, alpha));
        fade.addColorStop(1, rgba(col, alpha * 0.08));
        b.beginPath();
        for (let i = 0; i < len; i++) {
          const y = cy - width(i, band) / 2;
          if (i) b.lineTo(xAt(i, x0, sub), y);
          else b.moveTo(xAt(i, x0, sub), y);
        }
        for (let i = len - 1; i >= 0; i--) b.lineTo(xAt(i, x0, sub), cy + width(i, band) / 2);
        b.closePath();
        b.fillStyle = fade;
        b.fill();
      }
      for (let k = 0; k < lines.length && len > 0; k++) {
        const bt = lines[k];
        const x = x0 + (L.t - bt.at) * SPEED;
        const i = clamp(Math.round(((x - x0) * HZ) / SPEED), 0, len - 1);
        const half = width(i, 0) / 2;
        const fade = bt.s * (1 - (x - x0) / (R - x0));
        b.fillStyle = c.dark ? rgba(WHITE, 0.4 * fade) : rgba(c.c1, 0.45 * fade);
        b.fillRect(x - 0.75, cy - half, 1.5, half * 2);
      }
      return !L.still && (L.sounding || flat < len || lines.length > 0);
    },
  };
}
