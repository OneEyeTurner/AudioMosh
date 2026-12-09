// The on-stage marks' drawings, ported from the signed-off prototype. Each draws around an alien in
// the 100 x 100 box of its disc and returns SVG markup for a layer behind the alien and one in
// front of it. `StageMark.svelte` puts each layer in an SVG 2.2 times the alien's size, from -60 to
// 160 in the box's units. The markup is built only from this file's numbers and the alien's own
// look, which `decode` has checked, never from text a peer sent. Whatever moves reads the beat
// values `beat.svelte.ts` writes on the mark's own element (`--mk-k` and the rest, `marks.ts`) and
// moves by transform and opacity only. This module has no Svelte or Tauri imports, so `node --test` runs
// `markArt.test.ts`.

import { INK, palette, type Look } from "./look.ts";
import { EYE_SPOTS, HEADS } from "./lookArt.ts";
import type { MarkId } from "./marks.ts";

export interface Canvas {
  /** The alien wearing the mark, as `decode` gives it, so every part is one this build draws. */
  a: Look;
  /** The alien's width on screen, in px. */
  size: number;
  /** Unique in the page: names the mark's gradients and clips. */
  id: string;
}
export interface Art {
  back?: string;
  front?: string;
}

/** The Headliner star's fill. Its ink outline makes it read on light cards; `appearance.ts` checks both. */
export const GOLD = "#facc15";

const f1 = (v: number) => (Math.round(v * 10) / 10).toString();
const clamp01 = (v: number) => Math.max(0, Math.min(1, v));
/** `n` px on screen, in the box's units, so a line keeps its width at any size. */
const px = (c: Canvas, n: number) => (n * 100) / c.size;
/** Under 30 px a mark draws fewer, bigger parts. */
const small = (c: Canvas) => c.size < 30;
/** Where each head's top sits in the box, for the marks that sit on the head: the first six heads
 * as the prototype placed them, the later ones where their hat sits (`HEADS`). */
const HEAD_TOP: Record<string, number> = { round: 18, egg: 22, bean: 31, bulb: 18, blob: 23, square: 26 };
const headTop = (c: Canvas) => HEAD_TOP[c.a.head] ?? HEADS[c.a.head]?.crown ?? 24;
/** Eyes that sit high (three and more) take the shades a step higher. */
const eyesHigh = (c: Canvas) => Math.min(...(EYE_SPOTS[c.a.eyes] ?? EYE_SPOTS.two).map((e) => e.y)) < 48;

/** A circle around the alien's disc, `r` from its centre. */
const around = (r: number, attrs: string) => `<circle cx="50" cy="50" r="${f1(r)}" ${attrs}/>`;

function star(cx: number, cy: number, r: number, inner = 0.45): string {
  const pts: string[] = [];
  for (let i = 0; i < 10; i++) {
    const rr = i % 2 ? r * inner : r;
    const t = (Math.PI / 5) * i - Math.PI / 2;
    pts.push(`${(cx + rr * Math.cos(t)).toFixed(2)},${(cy + rr * Math.sin(t)).toFixed(2)}`);
  }
  return pts.join(" ");
}

const sparkle = (x: number, y: number, r: number) =>
  `M${f1(x)} ${f1(y - r)} Q${f1(x)} ${f1(y)} ${f1(x + r)} ${f1(y)} Q${f1(x)} ${f1(y)} ${f1(x)} ${f1(y + r)} Q${f1(x)} ${f1(y)} ${f1(x - r)} ${f1(y)} Q${f1(x)} ${f1(y)} ${f1(x)} ${f1(y - r)} Z`;

const cow = (stroke: string) => `<g stroke="${INK}" stroke-width="${stroke}" stroke-linecap="round" stroke-linejoin="round">
    <path d="M-8 6 v6 M-3 6 v6 M3 6 v6 M8 6 v6" stroke-width="${f1(Number(stroke) * 1.4)}"/><ellipse rx="12" ry="7.5" fill="#fff"/>
    <circle cx="-4" cy="-2" r="2.8" fill="${INK}" stroke="none"/><circle cx="5" cy="2.5" r="2.2" fill="${INK}" stroke="none"/>
    <path d="M11 -9 l-2 -3.5 M16 -9 l1 -3.5"/><ellipse cx="14" cy="-4" rx="5.5" ry="4.5" fill="#fff"/><ellipse cx="17" cy="-2.6" rx="2.6" ry="2" fill="#fda4af" stroke="none"/></g>`;

const STACHE = "M50 60 C45 56 38 56 33 60 C30 62.5 26.5 63 24.5 60.5 C23 58.5 24.5 55.5 27 56.2 C25.6 57.6 26.6 59.6 28.6 59 C34 53 43 52 50 56.5 Z";

/** Each mark's drawing. */
export const ART = {
  /* ---- Practical: clear at 16 to 24 px, 3:1 on every ground in both themes ---- */
  ring(c) {
    const w = Math.max(px(c, 2.5), 2.2);
    return { back: around(50 + px(c, 2) + w / 2, `fill="none" class="acc" stroke-width="${f1(w)}"`) };
  },
  star(c) {
    const pts = star(85, 15, Math.max(14, px(c, 5.5)), 0.48);
    return {
      front: `<polygon points="${pts}" class="cut" stroke-width="${f1(px(c, 3))}"/><polygon points="${pts}" fill="${GOLD}" stroke="${INK}" stroke-width="${f1(Math.max(px(c, 1.2), 1.6))}" stroke-linejoin="round"/>`,
    };
  },
  eq(c) {
    // The badge is the strong accent, which white reads on, edged in the accent text color, which reads on every ground.
    const H = Math.max(26, px(c, 10));
    const W = H * 1.3;
    const x = 100 - W * 0.58;
    const y = 100 - H * 0.6;
    const bw = W * 0.14;
    const gap = W * 0.1;
    const x0 = x + (W - (3 * bw + 2 * gap)) / 2;
    const pill = `x="${f1(x)}" y="${f1(y)}" width="${f1(W)}" height="${f1(H)}" rx="${f1(H / 2)}"`;
    const bars = [0, 1, 2]
      .map((i) => `<rect class="eqb" data-css="--v: var(--mk-l${i})" x="${f1(x0 + i * (bw + gap))}" y="${f1(y + H * 0.2)}" width="${f1(bw)}" height="${f1(H * 0.6)}" rx="${f1(bw / 2)}" fill="#fff"/>`)
      .join("");
    return {
      front: `<rect ${pill} class="cut" stroke-width="${f1(px(c, 3))}"/><rect ${pill} fill="var(--accent-strong)" class="acc" stroke-width="${f1(px(c, 1.5))}"/>${bars}`,
    };
  },
  pulse(c) {
    // Thicker on the beat: a wider ring over the ring, as opaque as the kick.
    const w = Math.max(px(c, 2.5), 2.2);
    const r = 50 + px(c, 2) + w / 2;
    return {
      back: `<g class="fb rip">${around(r, `fill="none" class="acc" stroke-width="${f1(Math.max(px(c, 1.5), 1.4))}"`)}</g>
        ${around(r, `fill="none" class="acc" stroke-width="${f1(w)}"`)}<g class="kick">${around(r, `fill="none" class="acc" stroke-width="${f1(w * 1.8)}"`)}</g>`,
    };
  },

  /* ---- Thematic: space, UFOs and aliens ---- */
  beam(c) {
    const k = small(c) ? 1.35 : 1;
    const top = -14;
    const ufo = `<g class="ufo"><g transform="translate(50 ${top}) scale(${k})" stroke="${INK}" stroke-width="${f1(Math.max(px(c, 1) / k, 1.5))}">
        <ellipse cx="0" cy="-5" rx="9" ry="8" fill="#e0f2fe" fill-opacity="0.9"/><ellipse cx="0" cy="1" rx="21" ry="5.5" fill="#cbd5e1"/>
        <circle cx="-11" cy="2" r="1.8" fill="#fde047" stroke-width="0.6"/><circle cx="0" cy="3" r="1.8" fill="#fde047" stroke-width="0.6"/><circle cx="11" cy="2" r="1.8" fill="#fde047" stroke-width="0.6"/></g></g>`;
    const y0 = top + 6 * k;
    const light = `points="${f1(50 - 9 * k)},${f1(y0)} ${f1(50 + 9 * k)},${f1(y0)} 98,104 2,104" fill="url(#b${c.id})"`;
    return {
      back: `<defs><linearGradient id="b${c.id}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="var(--beam)" stop-opacity="0.95"/><stop offset="1" stop-color="var(--beam)" stop-opacity="0"/></linearGradient></defs>
        <polygon class="beamlight" ${light}/>`,
      front: `<polygon class="beamlight" ${light} opacity="0.5" data-css="mix-blend-mode: screen"/>${ufo}`,
    };
  },
  moon(c) {
    const r = Math.max(small(c) ? 13 : 11, px(c, 3.6));
    const rx = 68;
    const ry = 20;
    const sw = f1(Math.max(px(c, 1.1), 1.4));
    // The moon is drawn twice, behind the alien on the upper half of its orbit and in front on the lower.
    const moon = (front: boolean) => `<g data-css="transform: translate(calc(var(--mk-mc) * ${rx}px), calc(var(--mk-ms) * ${ry}px)); opacity: ${front ? "var(--mk-mf)" : "calc(1 - var(--mk-mf))"}">
        <circle cx="50" cy="50" r="${f1(r)}" fill="#e2e8f0" stroke="${INK}" stroke-width="${sw}"/>
        ${small(c) ? "" : `<circle cx="${f1(50 - r * 0.3)}" cy="${f1(50 - r * 0.2)}" r="${f1(r * 0.22)}" fill="#94a3b8"/><circle cx="${f1(50 + r * 0.35)}" cy="${f1(50 + r * 0.3)}" r="${f1(r * 0.16)}" fill="#94a3b8"/>`}</g>`;
    const path = small(c) ? "" : `<ellipse cx="50" cy="50" rx="${rx}" ry="${ry}" fill="none" stroke="var(--muted)" stroke-opacity="0.55" stroke-width="${f1(px(c, 1))}" stroke-dasharray="${f1(px(c, 2))} ${f1(px(c, 3))}"/>`;
    return { back: `<g transform="rotate(-16 50 50)">${path}${moon(false)}</g>`, front: `<g transform="rotate(-16 50 50)">${moon(true)}</g>` };
  },
  signal(c) {
    const radii = small(c) ? [16, 32] : [13, 23, 33];
    const w = f1(Math.max(px(c, small(c) ? 2.8 : 2.2), 2.6));
    const cy = 8;
    const a0 = (-150 * Math.PI) / 180;
    const a1 = (-30 * Math.PI) / 180;
    const arcs = radii
      .map((r, i) => {
        const d = `M${f1(50 + r * Math.cos(a0))} ${f1(cy + r * Math.sin(a0))} A${r} ${r} 0 0 1 ${f1(50 + r * Math.cos(a1))} ${f1(cy + r * Math.sin(a1))}`;
        return `<path d="${d}" fill="none" stroke="var(--sig)" stroke-width="${w}" stroke-linecap="round" data-css="opacity: calc(0.18 + var(--mk-f${small(c) ? i * 2 : i}) * 0.82)"/>`;
      })
      .join("");
    return { front: `<circle cx="50" cy="${cy}" r="${f1(Math.max(4, px(c, 1.6)))}" fill="var(--sig)"/>${arcs}` };
  },
  stars(c) {
    const angles = small(c) ? [-145, -90, -35] : [-160, -125, -90, -55, -20];
    const pts = angles.map((a) => [50 + 62 * Math.cos((a * Math.PI) / 180), 54 + 62 * Math.sin((a * Math.PI) / 180)]);
    const r = Math.max(small(c) ? 15 : 9, px(c, 2.6));
    const lines = small(c) ? "" : `<path d="M${pts.map(([x, y]) => `${f1(x)} ${f1(y)}`).join(" L")}" fill="none" stroke="var(--dust)" stroke-opacity="0.55" stroke-width="${f1(px(c, 1))}"/>`;
    const stars = pts
      .map(([x, y], i) => {
        const v = `var(--mk-c${small(c) ? [0, 2, 4][i] : i})`;
        return `<polygon class="fb" points="${star(x, y, r, 0.45)}" fill="#fde047" stroke="${INK}" stroke-width="${f1(Math.max(px(c, 0.9), 1.2))}" stroke-linejoin="round" data-css="opacity: calc(0.35 + ${v} * 0.65); transform: scale(calc(0.78 + ${v} * 0.4))"/>`;
      })
      .join("");
    return { front: lines + stars };
  },

  /* ---- Auras ---- */
  nebula(c) {
    const skin = palette(c.a).skin;
    const blob = (dx: number, dy: number, r: number, fill: string) => `<circle cx="${50 + dx}" cy="${50 + dy}" r="${r}" fill="${fill}"/>`;
    return {
      back: `<defs><radialGradient id="n${c.id}"><stop offset="0.45" stop-color="${skin}" stop-opacity="0.85"/><stop offset="1" stop-color="${skin}" stop-opacity="0"/></radialGradient>
          <radialGradient id="m${c.id}"><stop offset="0.4" stop-color="var(--accent)" stop-opacity="0.75"/><stop offset="1" stop-color="var(--accent)" stop-opacity="0"/></radialGradient></defs>
        <g class="fb neb"><g class="fb neb-turn">${blob(-12, -6, 62, `url(#m${c.id})`)}${blob(12, 8, 64, `url(#n${c.id})`)}</g></g>`,
    };
  },
  plasma(c) {
    const w = Math.max(px(c, 3.5), 3);
    const r = 50 + px(c, 2.5) + w / 2;
    // Each dash turns with the halo's spin at its own speed and direction.
    const dash = (col: string, len: number, turn: number, off: number) =>
      `<g class="fb spin" data-css="--turn: ${turn}; --off: ${off}">${around(r, `fill="none" stroke="${col}" stroke-width="${f1(w)}" stroke-linecap="round" pathLength="100" stroke-dasharray="${len} ${100 - len}"`)}</g>`;
    return {
      back:
        around(r, `fill="none" stroke="var(--accent)" stroke-opacity="0.35" stroke-width="${f1(w)}"`) +
        dash("#e879f9", 22, 1, 0) + dash("#22d3ee", 16, -1.6, 40) + dash("#a78bfa", 26, 2.3, 70) +
        `<g class="fb burst">${around(r, `fill="none" stroke="#fff" stroke-width="${f1(w)}"`)}</g>`,
    };
  },
  dust(c) {
    const spots = small(c) ? [[8, 70], [92, 62], [50, 98]] : [[4, 70], [94, 64], [20, 96], [80, 98], [-4, 40], [104, 30], [36, 104], [64, 106]];
    const r = Math.max(small(c) ? 15 : 8, px(c, 2.4));
    const items = spots
      .map(([x, y], i) => {
        const gate = small(c) ? 1 : clamp01(1 - i * 0.12);
        // More sparkles show the louder the song: the i-th from about an eighth of the energy up.
        const on = small(c) ? "1" : `clamp(0, calc(var(--mk-e) * 8 - ${i} + 1.5), 1)`;
        const still = [18, 30, 12, 24, 36, 8, 20, 28][i];
        return `<g data-css="opacity: ${on}"><path class="sd" data-css="--dur: ${(2.2 + (i % 3) * 0.5).toFixed(1)}s; --del: -${(i * 0.37).toFixed(2)}s; --still: ${still}" d="${sparkle(x, y, r * (0.8 + gate * 0.25))}" fill="var(--dust)" stroke="${INK}" stroke-opacity="0.5" stroke-width="${f1(Math.max(px(c, 0.6), 0.8))}"/></g>`;
      })
      .join("");
    const burst = [0, 60, 120, 180, 240, 300]
      .map((a) => {
        const t = (a * Math.PI) / 180;
        return `<path d="${sparkle(50 + Math.cos(t) * 64, 50 + Math.sin(t) * 60, r)}" fill="var(--dust)"/>`;
      })
      .join("");
    return { front: items + `<g class="fb burst">${burst}</g>` };
  },

  /* ---- Silly ---- */
  partyHat(c) {
    const base = headTop(c) + 5;
    const tip = base - 36;
    const sw = f1(Math.max(px(c, 1.3), 2.4));
    const cone = `40,${base} 72,${base} 56,${tip}`;
    const stripes = [0, 1, 2, 3].map((i) => `<rect x="30" y="${f1(tip + 4 + i * 9)}" width="60" height="4.5" fill="#fde047" transform="rotate(-24 60 ${f1(tip + 6 + i * 9)})"/>`).join("");
    const conf = ([[-26, -18, "#f87171"], [24, -22, "#4ade80"], [-30, 6, "#60a5fa"], [30, 4, "#fde047"], [-8, -30, "#c084fc"], [10, -28, "#fb923c"]] as const)
      .map(([cx, cy, col]) => `<rect class="conf" x="54" y="${f1(tip - 2)}" width="5" height="3" fill="${col}" data-css="--cx: ${cx}px; --cy: ${cy}px"/>`)
      .join("");
    const hs = small(c) ? 1.5 : 1.25;
    return {
      front: `<g transform="rotate(14 56 ${base}) translate(56 ${base}) scale(${hs}) translate(-56 -${base})">
          <defs><clipPath id="h${c.id}"><polygon points="${cone}"/></clipPath></defs>
          <polygon points="${cone}" fill="#f472b6"/>
          <g clip-path="url(#h${c.id})">${stripes}</g>
          <polygon points="${cone}" fill="none" stroke="${INK}" stroke-width="${sw}" stroke-linejoin="round"/>
          <path d="M38 ${base} Q56 ${base + 5} 74 ${base}" fill="none" stroke="#fff" stroke-width="${sw}" stroke-linecap="round"/>
          ${conf}
          <g class="pom"><circle cx="56" cy="${tip - 1}" r="${f1(Math.max(6, px(c, 2)))}" fill="#fff" stroke="${INK}" stroke-width="${sw}"/></g>
        </g>`,
    };
  },
  shades(c) {
    const y = eyesHigh(c) ? 41 : 42;
    const lens = (x: number) => `<rect x="${x}" y="${y + 5}" width="25" height="9"/><rect x="${x + 4}" y="${y + 14}" width="17" height="4"/>`;
    return {
      front: `<g class="shades" shape-rendering="crispEdges">
          <defs><clipPath id="s${c.id}">${lens(22)}${lens(53)}</clipPath></defs>
          <g fill="#0b0b12"><rect x="17" y="${y}" width="66" height="5"/>${lens(22)}${lens(53)}</g>
          <g fill="#fff"><rect x="26" y="${y + 7}" width="4" height="3"/><rect x="30" y="${y + 10}" width="3" height="3"/><rect x="57" y="${y + 7}" width="4" height="3"/><rect x="61" y="${y + 10}" width="3" height="3"/></g>
          <g clip-path="url(#s${c.id})"><g class="glint"><rect x="10" y="${y}" width="6" height="22" fill="#fff" fill-opacity="0.75" transform="skewX(-25)"/></g></g>
        </g>`,
    };
  },
  cowFan(c) {
    const k = small(c) ? 2 : 1.2;
    const sw = f1(Math.max(px(c, 0.9) / k, 1.3));
    return {
      front: `<g transform="translate(-8 84) scale(${k})">${cow(sw)}
          <g class="stick"><rect x="13" y="-34" width="4.5" height="26" rx="2.2" fill="#bef264" stroke="${INK}" stroke-width="${sw}"/><circle cx="15.2" cy="-32" r="6" fill="#bef264" fill-opacity="0.35"/></g>
        </g>`,
    };
  },
  stache(c) {
    const right = STACHE.replace(/(-?\d+(?:\.\d+)?) (-?\d+(?:\.\d+)?)/g, (_, x: string, y: string) => `${f1(100 - Number(x))} ${y}`);
    const s = small(c) ? 1.6 : 1.2;
    return {
      front: `<g transform="translate(50 59) scale(${s}) translate(-50 -59)" fill="${INK}" stroke="${INK}" stroke-width="${f1(Math.max(px(c, 0.6) / s, 0.8))}" stroke-linejoin="round">
          <path class="tipl" d="${STACHE}"/><path class="tipr" d="${right}"/></g>`,
    };
  },
} satisfies Record<MarkId, (c: Canvas) => Art>;

/** `id`'s drawing around the alien `c` describes. */
export function drawMark(id: MarkId, c: Canvas): Art {
  return ART[id](c);
}
