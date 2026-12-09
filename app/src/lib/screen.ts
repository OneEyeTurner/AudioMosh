// Where things are on this screen, for the lasers and the aliens at work in menus. Reads the DOM,
// so it has no tests of its own; the rules it serves are in `lasers.ts`. Boxes are viewport pixels,
// which the fixed overlays draw in.

import { originOf, type Pt, type Spot } from "./lasers";

export interface Box { l: number; t: number; r: number; b: number }

const clips = (el: Element) => {
  const cs = getComputedStyle(el);
  return cs.overflowX !== "visible" || cs.overflowY !== "visible";
};
const viewport = (): Box => ({ l: 0, t: 0, r: innerWidth, b: innerHeight });
const meet = (a: Box, b: Box): Box => ({ l: Math.max(a.l, b.l), t: Math.max(a.t, b.t), r: Math.min(a.r, b.r), b: Math.min(a.b, b.b) });
const real = (b: Box) => b.r - b.l > 2 && b.b - b.t > 2;
const boxOf = (el: Element): Box => {
  const r = el.getBoundingClientRect();
  return { l: r.left, t: r.top, r: r.right, b: r.bottom };
};
const clamp = (x: number, lo: number, hi: number) => (lo > hi ? (lo + hi) / 2 : Math.max(lo, Math.min(hi, x)));

/** The part of `el` the user can see: inside every box that clips it and the window. Null when none
 * of it shows. Body and the root clip only at the window. */
export function visibleBox(el: Element): Box | null {
  let v = meet(boxOf(el), viewport());
  for (let p = el.parentElement; p && p !== document.body; p = p.parentElement) {
    if (clips(p)) v = meet(v, boxOf(p));
  }
  return real(v) ? v : null;
}

/** Whether `el` is laid out at all: a layout that does not show it has no box. */
const laidOut = (el: Element) => el.getClientRects().length > 0;

/** Where a point on `el` is, or where it would be: on the element when it shows, else clamped into
 * the nearest box that clips it and shows, so the point still says which way. `edge` is set when
 * that box is the window or the room's own scroll area: the element is off screen. */
export function pointOn(el: Element, at: (b: Box) => Pt): { point: Pt; box: Box; edge: boolean } | null {
  if (!laidOut(el)) return null;
  const box = boxOf(el);
  const want = at(box);
  const vis = visibleBox(el);
  if (vis) return { point: { x: clamp(want.x, vis.l + 2, vis.r - 2), y: clamp(want.y, vis.t + 2, vis.b - 2) }, box: vis, edge: false };
  for (let p = el.parentElement; p && p !== document.body; p = p.parentElement) {
    if (!clips(p)) continue;
    const pv = visibleBox(p);
    if (!pv) continue;
    const point = { x: clamp(want.x, pv.l + 10, pv.r - 10), y: clamp(want.y, pv.t + 10, pv.b - 10) };
    return { point, box: chip(point), edge: outermost(p) };
  }
  const v = viewport();
  const point = { x: clamp(want.x, 10, v.r - 10), y: clamp(want.y, 10, v.b - 10) };
  return { point, box: chip(point), edge: true };
}

/** The small box a shot at the edge of a clipped area aims at. */
const chip = (p: { x: number; y: number }) => ({ l: p.x - 14, r: p.x + 14, t: p.y - 6, b: p.y + 6 });

/** No box above `el` clips it but the window. */
function outermost(el: Element): boolean {
  for (let p = el.parentElement; p && p !== document.body; p = p.parentElement) if (clips(p)) return false;
  return true;
}

export const center = (b: Box): Pt => ({ x: (b.l + b.r) / 2, y: (b.t + b.b) / 2 });

/** The elements carrying `data-aim="id"`, in page order. An `AIM.inside` path, aims split by
 * spaces, finds its last aim inside the ones before it. */
export const aimed = (id: string) => [...document.querySelectorAll(id.split(" ").map((p) => `[data-aim="${CSS.escape(p)}"]`).join(" "))];

/** The first of `els` that shows, else the first laid out at all. */
export function firstShown<T extends Element>(els: readonly T[]): T | undefined {
  return els.find((el) => laidOut(el) && visibleBox(el)) ?? els.find(laidOut);
}

const inBox = (p: Pt, b: Box) => p.x > b.l && p.x < b.r && p.y > b.t && p.y < b.b;

/** Whether `el` shows to the eye: some of it is in view, and its middle lies under no open panel
 * that stacks over the sky (`data-cover`) and does not hold it. A saucer faded out of a control's
 * way (`clear`) does not show either. */
function seen(el: Element, kind: Spot["kind"]): boolean {
  const vis = laidOut(el) ? visibleBox(el) : null;
  if (!vis || (kind === "saucer" && el.classList.contains("clear"))) return false;
  const mid = center(vis);
  return ![...document.querySelectorAll("[data-cover]")].some((p) => !p.contains(el) && inBox(mid, boxOf(p)));
}

/** Where a member's alien is, by `originOf`'s order: at work (`data-presence`), its saucer
 * (`data-saucer`), its other `data-alien` marks, then the button that holds every alien
 * (`data-aliens`). `home` passes over the one at work. Null when none of these is here. */
export function alienAt(member: number, home = false): Pt | null {
  const spot = (el: Element, kind: Spot["kind"]) => ({ el, kind, laidOut: laidOut(el), shows: seen(el, kind) });
  const kindOf = (el: Element) => (el.hasAttribute("data-presence") ? "work" : el.hasAttribute("data-saucer") ? "saucer" : "card");
  const at = originOf([
    ...[...document.querySelectorAll(`[data-alien="${member}"]`)].map((el) => spot(el, kindOf(el))),
    ...[...document.querySelectorAll("[data-aliens]")].map((el) => spot(el, "crew")),
  ], home);
  return at ? (pointOn(at.el, center)?.point ?? null) : null;
}
