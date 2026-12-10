// Sparks: every beat throws a burst off the cover's edge, and embers rise between beats. The sparks
// live in a pool that is never reallocated.

import { TAU, WHITE, clipAbove, glowAt, lighter, mixInto, rgba, rng, squircleR } from "./paint.ts";
import type { Painter, Rgb, Scene } from "./paint.ts";

const POOL = 400;

interface Spark {
  x: number;
  y: number;
  vx: number;
  vy: number;
  age: number;
  life: number;
  size: number;
  hue: number;
  tw: number;
}

export function sparks(): Painter {
  const pool: Spark[] = Array.from({ length: POOL }, () => ({ x: 0, y: 0, vx: 0, vy: 0, age: 0, life: 1, size: 1, hue: 0, tw: 0 }));
  let alive = 0;
  const chance = rng(5);
  let seen = 0;
  let embers = 0;
  const col: Rgb = [0, 0, 0];
  const core: Rgb = [0, 0, 0];

  /** Throws a spark off the cover's edge: `fast` from a beat of strength `s`, else an ember, with
   * `r` for its chances. When the pool is full the oldest spark goes. */
  const emit = (g: Scene, fast: boolean, s: number, r: () => number) => {
    const R = g.coverS / 2;
    const th = (r() * 2 - 1) * Math.PI * (fast ? 0.85 : 0.6);
    const rr = squircleR(th, R + 1, g.hasCover ? 5 : 2);
    const dx = Math.cos(th);
    const dy = Math.sin(th);
    const sp = fast ? 90 + 230 * s * (0.4 + 0.6 * r()) : 12 + 30 * r();
    let q: Spark;
    if (alive === POOL) {
      q = pool[0];
      pool.copyWithin(0, 1);
      pool[POOL - 1] = q;
    } else q = pool[alive++];
    q.x = g.cx + dx * rr;
    q.y = g.cy + dy * rr;
    q.vx = dx * sp + (fast ? 40 : 14);
    q.vy = dy * sp - (fast ? 0 : 10);
    q.age = 0;
    q.life = fast ? 0.6 + 0.9 * r() : 1.4 + 1.6 * r();
    q.size = fast ? 1.2 + 2.2 * r() : 0.8 + 1.3 * r();
    q.hue = r();
    q.tw = r() * TAU;
  };

  return {
    draw(b, _front, g, L) {
      clipAbove(b, g);
      const c = g.colors;
      const v = g.view;
      const R = g.coverS / 2;
      const c1 = L.sounding ? c.c1 : c.gray;
      const c2 = L.sounding ? c.c2 : c.gray;
      lighter(b, c);
      glowAt(b, c1, c2, g.cx, g.cy, R * 0.3, R + 18 + 36 * L.bass, (c.dark ? 0.25 : 0.18) + (c.dark ? 0.45 : 0.3) * L.bass);
      if (L.still) {
        // Bursts frozen in the air, thrown again from the same seed on every still frame, which
        // comes only when something changed: the same scatter, around the cover where it is now.
        alive = 0;
        const rr = rng(21);
        for (let i = 0; i < 44; i++) {
          emit(g, i < 30, 0.8, rr);
          const q = pool[alive - 1];
          const a = rr() * 0.9;
          q.x += q.vx * a;
          q.y += q.vy * a;
          q.age = a * q.life * 0.8;
        }
      } else {
        for (let i = 0; i < L.beats.length; i++) {
          const bt = L.beats[i];
          if (bt.at <= seen) continue;
          seen = bt.at;
          const n = 18 + 40 * bt.s;
          for (let k = 0; k < n; k++) emit(g, true, bt.s, chance);
        }
        if (L.sounding) {
          embers += L.dt * (3 + 36 * L.loud * L.loud);
          while (embers >= 1) {
            embers--;
            emit(g, false, 0, chance);
          }
        }
        const drag = Math.exp(-L.dt * 1.7);
        let kept = 0;
        for (let i = 0; i < alive; i++) {
          const q = pool[i];
          q.vx *= drag;
          q.vy = q.vy * drag - 9 * L.dt;
          q.x += q.vx * L.dt;
          q.y += q.vy * L.dt;
          q.age += L.dt;
          if (q.age < q.life && q.x > v.x - 10 && q.x < v.x + v.w + 10 && q.y > v.y - 10 && q.y < v.y + v.h + 10) {
            pool[i] = pool[kept];
            pool[kept++] = q;
          }
        }
        alive = kept;
      }
      for (let i = 0; i < alive; i++) {
        const q = pool[i];
        const k = 1 - q.age / q.life;
        const tw = 0.7 + 0.3 * Math.sin(q.tw + q.age * (10 + 30 * L.high));
        const a = Math.pow(k, 1.4) * tw;
        mixInto(col, c1, c2, q.hue);
        b.fillStyle = rgba(col, a * (c.dark ? 0.35 : 0.25));
        b.beginPath();
        b.arc(q.x, q.y, q.size * 2.6, 0, TAU);
        b.fill();
        if (Math.hypot(q.vx, q.vy) > 40) {
          b.strokeStyle = rgba(col, a * 0.7);
          b.lineWidth = q.size * 0.9;
          b.lineCap = "round";
          b.beginPath();
          b.moveTo(q.x - q.vx * 0.035, q.y - q.vy * 0.035);
          b.lineTo(q.x, q.y);
          b.stroke();
        }
        b.fillStyle = rgba(mixInto(core, col, WHITE, c.dark ? 0.45 : 0), a);
        b.beginPath();
        b.arc(q.x, q.y, q.size, 0, TAU);
        b.fill();
      }
      return !L.still && (alive > 0 || L.sounding);
    },
  };
}
