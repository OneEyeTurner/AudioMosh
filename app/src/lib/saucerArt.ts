// The saucer's drawings, ported from the signed-off prototype. Every hull, dome, rim, light style,
// pattern and decal draws inside the saucer's 120 x 100 box, so `flight.ts`'s footprint holds for
// all of them. The trail is the one thing that leaves the box: it draws behind the saucer, to the
// left of it, and `Saucer.svelte` flips it with the saucer. The markup is built only from this
// file's numbers and a saucer look `decode` has checked, never from text a peer sent. The app's CSP
// drops style attributes, so an element that needs a style carries it in `data-css`, which
// `Saucer.svelte` sets through the CSSOM. This module has no Svelte or Tauri imports, so
// `node --test` runs `saucerArt.test.ts`.

import { INK, color, shade } from "./look.ts";
import { f2, heart, star } from "./lookArt.ts";
import { RAINBOW, saucerRole, type SaucerLook } from "./saucer.ts";

/** The ellipse the hull's rim sits on, in the 120 x 100 box: where the lights, the pattern and the decal go. */
export interface Rim { cy: number; rx: number; ry: number }

export const RIM: Record<string, Rim> = {
  classic: { cy: 70, rx: 54, ry: 11 },
  flat: { cy: 71, rx: 58, ry: 8 },
  ringed: { cy: 72, rx: 36, ry: 13 },
  pod: { cy: 72, rx: 40, ry: 12 },
  bell: { cy: 72, rx: 46, ry: 11 },
  stacked: { cy: 70, rx: 50, ry: 9 },
  wedge: { cy: 75, rx: 52, ry: 8 },
  teacup: { cy: 74, rx: 30, ry: 9 },
  jelly: { cy: 69, rx: 48, ry: 8 },
  orb: { cy: 74, rx: 42, ry: 7 },
};

/** A point on the rim's ellipse, at angle `t` along its front half. */
const on = (rim: Rim, t: number, kx = 1, ky = 1) => ({ x: 60 - Math.cos(t) * rim.rx * kx, y: rim.cy + Math.sin(t) * rim.ry * ky });
const pt = (n: number) => f2(n);

function hullSvg(hull: string, paint: string): string {
  const dk = shade(paint, -0.07);
  switch (hull) {
    case "classic": return `<ellipse cx="60" cy="78" rx="30" ry="9" fill="${paint}" stroke-width="2.5"/><ellipse cx="60" cy="70" rx="54" ry="11" fill="${paint}" stroke-width="3"/>`;
    case "flat": return `<ellipse cx="60" cy="76" rx="18" ry="5" fill="${paint}" stroke-width="2.5"/><ellipse cx="60" cy="71" rx="58" ry="8" fill="${paint}" stroke-width="3"/><path d="M6 71 Q60 76 114 71" fill="none" stroke-width="1.5" stroke-opacity="0.5"/>`;
    case "ringed": return `<ellipse cx="60" cy="72" rx="36" ry="13" fill="${paint}" stroke-width="3"/>`;
    case "pod": return `<path d="M18 70 L6 82 L24 78 Z M102 70 L114 82 L96 78 Z" fill="${paint}" stroke-width="2.5"/><rect x="20" y="60" width="80" height="24" rx="12" fill="${paint}" stroke-width="3"/>`;
    case "bell": return `<path d="M12 82 Q60 70 108 82 L102 88 Q60 98 18 88 Z" fill="${dk}" stroke-width="2.5"/><ellipse cx="60" cy="72" rx="46" ry="11" fill="${paint}" stroke-width="3"/>`;
    case "stacked": return `<ellipse cx="60" cy="84" rx="26" ry="6" fill="${dk}" stroke-width="2.5"/><ellipse cx="60" cy="78" rx="40" ry="7.5" fill="${dk}" stroke-width="2.5"/><ellipse cx="60" cy="70" rx="50" ry="9" fill="${paint}" stroke-width="3"/>`;
    case "wedge": return `<path d="M4 76 L60 63 L116 76 L60 89 Z" fill="${paint}" stroke-width="3"/><path d="M4 76 L60 82 L116 76" fill="none" stroke-width="1.5" stroke-opacity="0.45"/>`;
    case "teacup": return `<ellipse cx="60" cy="92" rx="44" ry="5.5" fill="${dk}" stroke-width="2.5"/><path d="M89 68 C104 66 104 84 86 84" fill="none" stroke-width="7"/><path d="M89 68 C104 66 104 84 86 84" fill="none" stroke="${paint}" stroke-width="3"/><path d="M28 62 H92 C92 80 80 91 60 91 C40 91 28 80 28 62 Z" fill="${paint}" stroke-width="3"/><ellipse cx="60" cy="62" rx="32" ry="4" fill="${dk}" stroke-width="2.5"/>`;
    case "jelly": {
      const legs = [24, 40, 60, 80, 96].map((x, i) => {
        const d = `M${x} 72 q${i % 2 ? 5 : -5} 7 0 12 q${i % 2 ? -5 : 5} 5 0 10`;
        return `<path d="${d}" fill="none" stroke-width="6" stroke-linecap="round"/><path d="${d}" fill="none" stroke="${paint}" stroke-width="2.6" stroke-linecap="round"/>`;
      });
      return `${legs.join("")}<path d="M10 72 C10 58 34 58 60 58 C86 58 110 58 110 72 Q60 80 10 72 Z" fill="${paint}" stroke-width="3"/>`;
    }
    case "orb": return `<circle cx="60" cy="80" r="17" fill="${dk}" stroke-width="2.8"/><ellipse cx="60" cy="74" rx="42" ry="7" fill="${paint}" stroke-width="3"/>`;
    default: return "";
  }
}

/** A dome's two halves: behind the rider, and in front of it. `t` is the tint. */
const DOMES: Record<string, { back: (t: string) => string; front: (t: string) => string }> = {
  bubble: {
    back: (t) => `<ellipse cx="60" cy="54" rx="31" ry="40" fill="${t}" fill-opacity="0.22"/>`,
    front: () => `<path d="M29 66 A31 40 0 0 1 91 66" fill="none" stroke="${INK}" stroke-width="2.5"/><path d="M40 34 A24 30 0 0 1 58 21" fill="none" stroke="#fff" stroke-opacity="0.7" stroke-width="3" stroke-linecap="round"/>`,
  },
  tall: {
    back: (t) => `<ellipse cx="60" cy="52" rx="28" ry="42" fill="${t}" fill-opacity="0.22"/>`,
    front: (t) => `<path d="M33.8 66 A28 42 0 0 1 86.2 66" fill="none" stroke="${INK}" stroke-width="2.5"/><path d="M60 10 V6" stroke="${INK}" stroke-width="2"/><circle cx="60" cy="4.4" r="2.6" fill="${t}" stroke="${INK}" stroke-width="1.4"/><path d="M42 32 A22 32 0 0 1 56 15" fill="none" stroke="#fff" stroke-opacity="0.7" stroke-width="3" stroke-linecap="round"/>`,
  },
  faceted: {
    back: (t) => `<polygon points="29,66 32,34 46,16 74,16 88,34 91,66" fill="${t}" fill-opacity="0.24"/>`,
    front: () => `<path d="M29 66 L32 34 L46 16 H74 L88 34 L91 66" fill="none" stroke="${INK}" stroke-width="2.5" stroke-linejoin="round"/><path d="M32 34 H88 M46 16 L52 34 M74 16 L68 34" fill="none" stroke="${INK}" stroke-width="1.3" stroke-opacity="0.55"/><path d="M36 40 L40 26" stroke="#fff" stroke-opacity="0.7" stroke-width="3" stroke-linecap="round"/>`,
  },
  fishbowl: {
    back: (t) => `<circle cx="60" cy="44" r="32" fill="${t}" fill-opacity="0.24"/>`,
    front: (t) => `<path d="M33 62 A32 32 0 1 1 87 62" fill="none" stroke="${INK}" stroke-width="2.5"/><ellipse cx="60" cy="13" rx="15" ry="3.5" fill="${t}" stroke="${INK}" stroke-width="2"/><circle cx="80" cy="34" r="2.4" fill="none" stroke="#fff" stroke-opacity="0.8" stroke-width="1.4"/><circle cx="84" cy="26" r="1.6" fill="none" stroke="#fff" stroke-opacity="0.8" stroke-width="1.2"/><path d="M38 34 A24 24 0 0 1 50 18" fill="none" stroke="#fff" stroke-opacity="0.7" stroke-width="3" stroke-linecap="round"/>`,
  },
  cage: {
    back: () => "",
    front: (t) => {
      const d = "M29 66 A31 40 0 0 1 91 66 M44 66 Q40 30 60 14 M76 66 Q80 30 60 14 M31 46 Q60 54 89 46";
      return `<path d="${d}" fill="none" stroke="${INK}" stroke-width="4.6" stroke-linecap="round"/><path d="${d}" fill="none" stroke="${t}" stroke-width="2" stroke-linecap="round"/><circle cx="60" cy="14" r="3" fill="${t}" stroke="${INK}" stroke-width="1.5"/>`;
    },
  },
  open: { back: () => "", front: () => "" },
};

/** What a rim adds: pieces behind the hull, and pieces on it. */
function rimSvg(style: string, rim: Rim, paint: string): { under: string; over: string } {
  const under: string[] = [];
  const over: string[] = [];
  switch (style) {
    case "ridged":
      for (let i = 1; i < 14; i++) {
        const p = on(rim, (Math.PI * i) / 14, 0.97, 0.9);
        over.push(`<path d="M${pt(p.x)} ${pt(p.y - 3)} L${pt(p.x)} ${pt(p.y + 1)}" stroke="${INK}" stroke-width="1.4" stroke-opacity="0.6"/>`);
      }
      break;
    case "studs":
      for (let i = 1; i < 10; i++) {
        const p = on(rim, (Math.PI * i) / 10, 0.88, 0.62);
        over.push(`<circle cx="${pt(p.x)}" cy="${pt(p.y)}" r="1.7" fill="${shade(paint, 0.12)}" stroke="${INK}" stroke-width="1"/>`);
      }
      break;
    case "scalloped":
      for (let i = 0; i < 8; i++) {
        const p = on(rim, (Math.PI * (i + 0.5)) / 8, 0.92, 0.98);
        under.push(`<circle cx="${pt(p.x)}" cy="${pt(p.y + 1.5)}" r="4.2" fill="${shade(paint, -0.05)}" stroke="${INK}" stroke-width="2"/>`);
      }
      break;
    case "double":
      over.push(`<ellipse cx="60" cy="${rim.cy + 1}" rx="${pt(rim.rx * 0.8)}" ry="${pt(rim.ry * 0.55)}" fill="none" stroke="${INK}" stroke-width="1.5" stroke-opacity="0.7"/>`);
      break;
    case "spikes": {
      const L = 60 - rim.rx;
      const R = 60 + rim.rx;
      const y = rim.cy;
      // The tips stop 3 units inside the box, even on the widest hull.
      const out = Math.min(9, L - 3);
      under.push(`<path d="M${L + 4} ${y - 4} L${L - out} ${y} L${L + 4} ${y + 4} Z M${R - 4} ${y - 4} L${R + out} ${y} L${R - 4} ${y + 4} Z" fill="${paint}" stroke="${INK}" stroke-width="2" stroke-linejoin="round"/>`);
      for (const t of [Math.PI / 3, (2 * Math.PI) / 3]) {
        const p = on(rim, t);
        under.push(`<path d="M${pt(p.x - 4)} ${pt(p.y - 2)} L${pt(p.x)} ${pt(p.y + 8)} L${pt(p.x + 4)} ${pt(p.y - 2)} Z" fill="${paint}" stroke="${INK}" stroke-width="2" stroke-linejoin="round"/>`);
      }
      break;
    }
  }
  return { under: under.join(""), over: over.join("") };
}

/** Which colors the lights show: one for all, or the rainbow. */
interface LightColors { at(i: number): string; glow: string }

function lightsSvg(style: string, rim: Rim, seed: number, lights: LightColors): string {
  const delay = (i: number) => `data-css="animation-delay: ${((i * 0.14 + seed * 0.37) % 1.2).toFixed(2)}s"`;
  switch (style) {
    case "chasers":
      return Array.from({ length: 7 }, (_, i) => {
        const p = on(rim, (Math.PI * (i + 1)) / 8, 0.82, 0.45);
        return `<circle class="light" cx="${pt(p.x)}" cy="${pt(p.y)}" r="2.8" fill="${lights.at(i)}" stroke="${INK}" stroke-width="1" ${delay(i)}/>`;
      }).join("");
    case "portholes":
      return Array.from({ length: 5 }, (_, i) => {
        const p = on(rim, (Math.PI * (i + 1)) / 6, 0.7, 0.3);
        return `<circle cx="${pt(p.x)}" cy="${pt(p.y)}" r="4.2" fill="${lights.at(i)}" stroke="${INK}" stroke-width="1.8"/><circle cx="${pt(p.x - 1.3)}" cy="${pt(p.y - 1.3)}" r="1.2" fill="#fff" fill-opacity="0.8"/>`;
      }).join("");
    case "strip": {
      const a = rim.rx * 0.86;
      const b = rim.ry * 0.42;
      const d = `M${pt(60 - a)} ${rim.cy} A${pt(a)} ${pt(b)} 0 0 0 ${pt(60 + a)} ${rim.cy}`;
      return `<path d="${d}" fill="none" stroke="${INK}" stroke-width="5.4" stroke-linecap="round"/><path class="light" d="${d}" fill="none" stroke="${lights.at(2)}" stroke-width="2.6" stroke-linecap="round" ${delay(0)}/>`;
    }
    case "blinkers":
      return [-1, 1].map((k, i) => `<circle class="light" cx="${pt(60 + k * rim.rx * 0.9)}" cy="${rim.cy}" r="4.6" fill="${lights.at(i * 3)}" stroke="${INK}" stroke-width="1.6" data-css="animation-delay: ${i * 0.6}s"/>`).join("");
    case "runway":
      return Array.from({ length: 11 }, (_, i) => {
        const p = on(rim, (Math.PI * (i + 1)) / 12, 0.86, 0.55);
        return `<circle class="light" cx="${pt(p.x)}" cy="${pt(p.y)}" r="1.9" fill="${i % 2 ? "#fff" : lights.at(i)}" stroke="${INK}" stroke-width="0.8" ${delay(i)}/>`;
      }).join("");
    default: return "";
  }
}

/** The pattern on the rim in `c`. `ink` is the classic: INK, a little see-through, as #153 draws its stripe and checks. */
function patternSvg(style: string, rim: Rim, c: string, ink: boolean): string {
  const op = ink ? 'fill-opacity="0.75"' : "";
  const sop = ink ? 'stroke-opacity="0.8"' : "";
  switch (style) {
    case "stripe": return `<rect x="0" y="${rim.cy - 2.5}" width="120" height="5" fill="${c}" ${op}/>`;
    case "checks": return Array.from({ length: 14 }, (_, i) => `<rect x="${4 + i * 8}" y="${rim.cy + (i % 2 ? 0 : -4)}" width="4" height="4" fill="${c}" ${ink ? 'fill-opacity="0.8"' : ""}/>`).join("");
    case "dots": return Array.from({ length: 13 }, (_, i) => `<circle cx="${6 + i * 9}" cy="${rim.cy + 1}" r="2" fill="${c}" ${op}/>`).join("");
    case "zigzag": return `<path d="M0 ${rim.cy + 2} ${Array.from({ length: 24 }, (_, i) => `L${(i + 1) * 5} ${rim.cy + (i % 2 ? 2 : -2.5)}`).join(" ")}" fill="none" stroke="${c}" stroke-width="1.8" ${sop}/>`;
    case "waves": return `<path d="M0 ${rim.cy} ${Array.from({ length: 12 }, () => "q5 -4 10 0").join(" ")}" fill="none" stroke="${c}" stroke-width="2" ${sop}/>`;
    case "panels": return Array.from({ length: 11 }, (_, i) => `<path d="M${10 + i * 10} 40 V100" stroke="${c}" stroke-width="1.3" stroke-opacity="${ink ? 0.5 : 0.9}"/>`).join("");
    default: return "";
  }
}

/** The decal on the rim. `dc` is its color, or null for the decal's own colors. */
function decalSvg(style: string, rim: Rim, dc: string | null): string {
  const x = 60;
  const y = rim.cy + 1.5;
  const big = (inner: string) => `<g transform="translate(${x} ${y}) scale(1.35) translate(${-x} ${-y})">${inner}</g>`;
  switch (style) {
    case "flames": return `<path d="M8 ${rim.cy + 4} q8 -12 14 -4 q4 -10 10 -2 q4 -8 10 0 q-10 10 -34 6 Z" fill="${dc ?? "#f97316"}" stroke="${INK}" stroke-width="1.2"/>`;
    case "stars": return [[22, -3], [40, 3], [80, 3], [98, -3]].map(([sx, sy]) => `<circle cx="${sx}" cy="${rim.cy + sy}" r="2" fill="${dc ?? "#fff"}" stroke="${INK}" stroke-width="0.8"/>`).join("");
    case "bolt": return big(`<path d="M${x + 3} ${y - 7} L${x - 4} ${y + 1} L${x + 1} ${y + 1} L${x - 2} ${y + 8} L${x + 6} ${y - 1} L${x + 1} ${y - 1} Z" fill="${dc ?? "#fde047"}" stroke="${INK}" stroke-width="1.2" stroke-linejoin="round"/>`);
    case "heart": return big(`<path d="${heart(x, y, 11)}" fill="${dc ?? "#fb7185"}" stroke="${INK}" stroke-width="1.2"/>`);
    case "planet": return big(`<circle cx="${x}" cy="${y}" r="4" fill="${dc ?? "#a78bfa"}" stroke="${INK}" stroke-width="1.2"/><ellipse cx="${x}" cy="${y}" rx="8" ry="2.2" fill="none" stroke="${INK}" stroke-width="1.2" transform="rotate(-15 ${x} ${y})"/>`);
    case "eye": return big(`<ellipse cx="${x}" cy="${y}" rx="6.5" ry="4" fill="#fff" stroke="${INK}" stroke-width="1.2"/><circle cx="${x + 0.6}" cy="${y}" r="2.4" fill="${dc ?? INK}"/><circle cx="${x + 0.6}" cy="${y}" r="1" fill="${INK}"/>`);
    case "moon": return big(`<path d="M${x + 2} ${y - 5.5} A5.6 5.6 0 1 0 ${x + 2} ${y + 5.5} A4.4 4.4 0 1 1 ${x + 2} ${y - 5.5} Z" fill="${dc ?? "#fde68a"}" stroke="${INK}" stroke-width="1.2"/>`);
    default: return "";
  }
}

/** Where the trail's box sits in the saucer's: 110 x 100, behind the saucer's left side. */
export const TRAIL_AT = { x: -82, y: 10 } as const;

/** The trail in its own 110 x 100 box, whose right edge sits under the saucer. `c(i)` is the color of piece `i`. */
function trailSvg(style: string, picked: string | null, lights: LightColors, id: string): string {
  const c = (i: number) => picked ?? lights.at(i);
  const y = 74;
  const at = (i: number, n: number) => 100 - (i * 96) / n;
  const piece = (i: number, inner: string) => `<g class="tr" data-css="animation-delay: ${(-i * 0.32).toFixed(2)}s">${inner}</g>`;
  switch (style) {
    case "sparkles": return [0, 1, 2, 3, 4].map((i) => piece(i, `<polygon points="${star(at(i, 5), y + (i % 2 ? -7 : 5), 6 - i * 0.7, 0.32, 4)}" fill="${c(i)}" stroke="${INK}" stroke-width="0.9"/>`)).join("");
    case "puffs": return [0, 1, 2, 3].map((i) => piece(i, `<circle cx="${at(i, 4)}" cy="${y + (i % 2 ? -3 : 3)}" r="${9 - i * 1.6}" fill="${c(i)}" fill-opacity="${0.75 - i * 0.12}" stroke="${INK}" stroke-width="1.2" stroke-opacity="${0.6 - i * 0.1}"/>`)).join("");
    case "rainbow": {
      const cols = picked ? [shade(picked, 0.06), picked, shade(picked, -0.08)] : RAINBOW.slice(0, 5);
      return cols.map((col, i) => `<path d="M110 ${y - 6 + i * 3} C88 ${y - 14 + i * 3} 64 ${y + 2 + i * 3} 40 ${y - 8 + i * 3} S6 ${y + i * 3} -4 ${y - 6 + i * 3}" fill="none" stroke="${col}" stroke-width="3.2" stroke-opacity="0.9"/>`).join("");
    }
    case "stars": return [0, 1, 2, 3].map((i) => piece(i, `<polygon points="${star(at(i, 4), y + (i % 2 ? -6 : 4), 6.5 - i)}" fill="${c(i)}" stroke="${INK}" stroke-width="1"/>`)).join("");
    case "bubbles": return [0, 1, 2, 3, 4].map((i) => piece(i, `<circle cx="${at(i, 5)}" cy="${y + (i % 2 ? -6 : 5)}" r="${5.5 - i * 0.6}" fill="${c(i)}" fill-opacity="0.22" stroke="${c(i)}" stroke-width="2"/><circle cx="${at(i, 5) - 1.6}" cy="${y + (i % 2 ? -6 : 5) - 1.6}" r="1.2" fill="#fff"/>`)).join("");
    case "comet": return `<defs><linearGradient id="c${id}" x1="1" x2="0"><stop offset="0" stop-color="${c(0)}"/><stop offset="1" stop-color="${c(0)}" stop-opacity="0"/></linearGradient></defs><path d="M112 ${y - 8} Q60 ${y - 3} 0 ${y} Q60 ${y + 3} 112 ${y + 8} Z" fill="url(#c${id})"/><path d="M112 ${y - 3} Q70 ${y - 1} 30 ${y} Q70 ${y + 1} 112 ${y + 3} Z" fill="#fff" fill-opacity="0.6"/>`;
    case "notes": return [0, 1, 2].map((i) => {
      const x = at(i, 3);
      const yy = y + (i % 2 ? -8 : 4);
      return piece(i, `<g fill="${c(i)}" stroke="${INK}" stroke-width="1.1"><ellipse cx="${x}" cy="${yy + 6}" rx="3.6" ry="2.8" transform="rotate(-20 ${x} ${yy + 6})"/><path d="M${x + 3.2} ${yy + 5} V${yy - 7} q5 2 6 6 q-3 -2 -4.4 -1.6 V${yy + 5}" stroke-linejoin="round"/></g>`);
    }).join("");
    case "hearts": return [0, 1, 2, 3].map((i) => piece(i, `<path d="${heart(at(i, 4), y + (i % 2 ? -5 : 4), 13 - i * 1.6)}" fill="${c(i)}" stroke="${INK}" stroke-width="1"/>`)).join("");
    case "bolts": {
      const d = `M112 ${y} L94 ${y - 7} L80 ${y + 4} L62 ${y - 7} L48 ${y + 5} L30 ${y - 5} L16 ${y + 4}`;
      return `<path d="${d}" fill="none" stroke="${INK}" stroke-width="5.6" stroke-linejoin="round" stroke-linecap="round"/><path d="${d}" fill="none" stroke="${c(0)}" stroke-width="2.6" stroke-linejoin="round" stroke-linecap="round"/>`;
    }
    default: return "";
  }
}

/** Every piece of one saucer's drawing, as markup, back to front: see `Saucer.svelte` for where each sits. */
export interface SaucerArt {
  rim: Rim;
  /** The glow under the saucer and the color of its beams: the lights' color, or violet for the rainbow. */
  glow: string;
  /** How far down the rider sits in the box: lower under an open top. */
  riderTop: number;
  domeBack: string;
  domeFront: string;
  /** The back half of a ringed hull's ring. */
  ringBack: string;
  /** The hull's rim pieces that sit behind it. */
  under: string;
  hull: string;
  /** The pattern, the decal and the rim pieces that sit on the hull: clipped to its rim. */
  over: string;
  /** The front half of a ringed hull's ring. */
  ringFront: string;
  lights: string;
  /** The trail, in its own box (`TRAIL_AT`). Empty for none. */
  trail: string;
}

/** `id` is unique in the page, for the trail's gradient; `seed` staggers the lights. */
export function drawSaucer(look: SaucerLook, id: string, seed: number): SaucerArt {
  const paint = color(saucerRole("paint"), look.paint).hex ?? "#cbd5e1";
  const tint = color(saucerRole("domeTint"), look.domeTint).hex ?? "#e0f2fe";
  const lc = color(saucerRole("lightColor"), look.lightColor);
  const rainbow = lc.kind === "classic" && lc.word === "rainbow";
  const lightHex = lc.hex ?? "#ffffff";
  const lights: LightColors = { at: (i) => (rainbow ? RAINBOW[i % RAINBOW.length] : lightHex), glow: rainbow ? "#c084fc" : lightHex };
  const pc = color(saucerRole("patternColor"), look.patternColor);
  const dc = color(saucerRole("decalColor"), look.decalColor);
  const tc = color(saucerRole("trailColor"), look.trailColor);
  const rim = RIM[look.hull] ?? RIM.classic;
  const dome = DOMES[look.dome] ?? DOMES.bubble;
  const pieces = rimSvg(look.rim, rim, paint);
  const ring = (d: string) => `<path d="${d}" fill="none" stroke="${INK}" stroke-width="7"/><path d="${d}" fill="none" stroke="${paint}" stroke-width="3.5"/>`;
  const ringed = look.hull === "ringed";
  return {
    rim,
    glow: lights.glow,
    riderTop: look.dome === "open" ? 14 : 8,
    domeBack: dome.back(tint),
    domeFront: dome.front(tint),
    ringBack: ringed ? `<ellipse cx="60" cy="72" rx="58" ry="10" fill="none" stroke="${INK}" stroke-width="7"/><ellipse cx="60" cy="72" rx="58" ry="10" fill="none" stroke="${paint}" stroke-width="3.5"/>` : "",
    under: pieces.under,
    hull: hullSvg(look.hull, paint),
    over: `${patternSvg(look.pattern, rim, pc.kind === "classic" ? INK : (pc.hex ?? INK), pc.kind === "classic")}${decalSvg(look.decal, rim, dc.kind === "classic" ? null : dc.hex)}${pieces.over}`,
    ringFront: ringed ? ring("M2 72 A58 10 0 0 0 118 72") : "",
    lights: lightsSvg(look.lights, rim, seed, lights),
    trail: trailSvg(look.trail, tc.kind === "classic" ? null : tc.hex, lights, id),
  };
}
