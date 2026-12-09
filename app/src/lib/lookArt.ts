// The numbers the alien is drawn from, in a 100 x 100 picture: the head outlines, where the eyes
// sit, and the helpers that build a star, a heart and a spiral. `Avatar.svelte` holds the rest of
// the drawing. This module has no Svelte or Tauri imports, so `node --test` runs `lookArt.test.ts`.

/** A number rounded to two places, so a path stays short. */
export const f2 = (n: number): number => +n.toFixed(2);

/** The points of a star with `n` tips around (cx, cy). `inner` is the inner radius over `r`. */
export function star(cx: number, cy: number, r: number, inner = 0.45, n = 5): string {
  const pts: string[] = [];
  for (let i = 0; i < n * 2; i++) {
    const rr = i % 2 ? r * inner : r;
    const t = (Math.PI / n) * i - Math.PI / 2;
    pts.push(`${f2(cx + rr * Math.cos(t))},${f2(cy + rr * Math.sin(t))}`);
  }
  return pts.join(" ");
}

/** A dizzy eye: a spiral of three turns from the middle of (cx, cy) out to radius r. */
export function spiral(cx: number, cy: number, r: number): string {
  const n = 40;
  const pts: string[] = [];
  for (let i = 0; i <= n; i++) {
    const t = (i / n) * Math.PI * 6;
    const rr = (i / n) * r;
    pts.push(`${(cx + rr * Math.cos(t)).toFixed(2)} ${(cy + rr * Math.sin(t)).toFixed(2)}`);
  }
  return `M${pts.join(" L")}`;
}

/** A heart of width w centered on (cx, cy). */
export function heart(cx: number, cy: number, w: number): string {
  const s = w / 20;
  const p = (x: number, y: number) => `${f2(cx + x * s)} ${f2(cy + y * s)}`;
  return `M${p(0, 7)} C${p(-12, -1)} ${p(-9, -10)} ${p(-4, -9)} C${p(-1.5, -8.5)} ${p(0, -6)} ${p(0, -5)} C${p(0, -6)} ${p(1.5, -8.5)} ${p(4, -9)} C${p(9, -10)} ${p(12, -1)} ${p(0, 7)} Z`;
}

/** A head's outline, where a hat sits (`crown`), and how far what grows on top moves (`lift`). */
export interface Head { d: string; crown: number; lift: number }
const head = (d: string, crown: number, lift = 0): Head => ({ d, crown, lift });

export const HEADS: Record<string, Head> = {
  round: head("M50 24 A32 32 0 1 1 49.99 24 Z", 24),
  egg: head("M50 22 C70 22 80 48 80 62 C80 80 66 90 50 90 C34 90 20 80 20 62 C20 48 30 22 50 22 Z", 22),
  bean: head("M50 34 C74 30 88 44 86 62 C84 80 68 88 50 86 C32 88 16 80 14 62 C12 44 26 30 50 34 Z", 32),
  bulb: head("M50 18 C76 18 88 34 86 50 C84 62 72 66 68 74 C64 84 58 90 50 90 C42 90 36 84 32 74 C28 66 16 62 14 50 C12 34 24 18 50 18 Z", 18),
  blob: head("M50 24 C62 20 76 28 80 40 C86 50 84 60 82 68 C80 80 70 90 56 88 C48 92 36 90 28 84 C18 76 14 64 18 54 C16 42 24 30 34 28 C40 24 44 26 50 24 Z", 23),
  square: head("M30 26 H70 Q82 26 82 38 V76 Q82 88 70 88 H30 Q18 88 18 76 V38 Q18 26 30 26 Z", 26),
  pear: head("M50 24 C61 24 66 33 68 42 C80 48 86 60 84 72 C82 85 68 92 50 92 C32 92 18 85 16 72 C14 60 20 48 32 42 C34 33 39 24 50 24 Z", 24),
  heart: head("M50 92 C34 82 14 68 14 46 C14 30 25 22 35 22 C43 22 48 27 50 32 C52 27 57 22 65 22 C75 22 86 30 86 46 C86 68 66 82 50 92 Z", 25),
  capsule: head("M50 16 C66 16 76 26 76 42 V70 C76 84 66 92 50 92 C34 92 24 84 24 70 V42 C24 26 34 16 50 16 Z", 16, -6),
  pill: head("M30 34 H70 C83 34 92 45 92 60 C92 75 83 86 70 86 H30 C17 86 8 75 8 60 C8 45 17 34 30 34 Z", 34, 4),
  gem: head("M35 22 H65 L86 46 L70 88 H30 L14 46 Z", 22),
  cloud: head("M30 38 C28 26 41 18 50 24 C58 15 75 19 75 32 C87 33 92 46 86 54 C93 64 87 79 75 80 C72 91 58 94 50 87 C42 94 28 91 25 80 C13 79 7 64 14 54 C8 45 15 35 30 38 Z", 22),
  ghost: head("M17 56 C17 31 32 18 50 18 C68 18 83 31 83 56 V90 L75 83 L67 91 L59 83 L50 91 L41 83 L33 91 L25 83 L17 90 Z", 18, -4),
  drop: head("M50 12 C58 28 82 44 82 64 C82 81 68 92 50 92 C32 92 18 81 18 64 C18 44 42 28 50 12 Z", 20, -8),
};

export interface Eye { x: number; y: number; r: number }

/** Where each eye count puts its eyes, and how big each is. */
export const EYE_SPOTS: Record<string, readonly Eye[]> = {
  one: [{ x: 50, y: 50, r: 13 }],
  two: [{ x: 38, y: 50, r: 9.5 }, { x: 62, y: 50, r: 9.5 }],
  three: [{ x: 32, y: 53, r: 7.5 }, { x: 50, y: 45, r: 8 }, { x: 68, y: 53, r: 7.5 }],
  four: [{ x: 28, y: 54, r: 6 }, { x: 42, y: 47, r: 6.5 }, { x: 58, y: 47, r: 6.5 }, { x: 72, y: 54, r: 6 }],
  five: [{ x: 25, y: 55, r: 5.2 }, { x: 37, y: 48, r: 5.6 }, { x: 50, y: 45, r: 6 }, { x: 63, y: 48, r: 5.6 }, { x: 75, y: 55, r: 5.2 }],
  odd: [{ x: 38, y: 49, r: 12 }, { x: 65, y: 53, r: 7 }],
};
