import { tick } from "svelte";
import type { KeyView } from "./api";
import { motion } from "./motion.svelte";
import { store } from "./store.svelte";

const FLIGHT_MS = 720;
const ROW_MS = 1200;
const STAGE_MS = 800;

export const win = $state<{ row: KeyView | null; stage: boolean }>({ row: null, stage: false });

let timers: ReturnType<typeof setTimeout>[] = [];
let ghost: HTMLElement | null = null;

function later(ms: number, fn: () => void) {
  timers.push(setTimeout(fn, ms));
}

function pulse() {
  win.stage = true;
  later(STAGE_MS, () => (win.stage = false));
}

function landing(from: DOMRect): { x: number; y: number; w: number; h: number; fade: boolean } | null {
  const art = document.querySelector<HTMLElement>('[data-testid="stage-card"] .art-glow')?.getBoundingClientRect();
  if (art?.width) return { x: art.left, y: art.top, w: art.width, h: art.height, fade: false };
  const title = document.querySelector<HTMLElement>('[data-testid="stage-card"] .who .title')?.getBoundingClientRect();
  if (title?.width) return { x: title.left, y: title.top + (title.height - from.height) / 2, w: from.width, h: from.height, fade: true };
  return null;
}

export async function land(k: KeyView) {
  for (const t of timers) clearTimeout(t);
  timers = [];
  ghost?.remove();
  win.row = k;
  win.stage = false;
  later(ROW_MS, () => (win.row = null));
  await tick();
  const id = `${k.member}-${k.source}`;
  const from = document.querySelector<HTMLElement>(`[data-testid="source-${id}"] .art, [data-testid="puck-${id}"] .cover`);
  const a = from?.getBoundingClientRect();
  const to = a?.width ? landing(a) : null;
  if (motion.reduce || store.settings.parkAliens || !from || !a || !to) return pulse();
  const art = to.fade ? null : document.querySelector<HTMLElement>('[data-testid="stage-card"] .art-glow');
  const [dx, dy, sx, sy] = [to.x - a.left, to.y - a.top, to.w / a.width, to.h / a.height];
  const copy = from.cloneNode(true) as HTMLElement;
  copy.removeAttribute("data-testid");
  Object.assign(copy.style, { width: "100%", height: "100%", display: "block", margin: "0" });
  const box = document.createElement("div");
  box.setAttribute("aria-hidden", "true");
  box.dataset.testid = "win-ghost";
  Object.assign(box.style, {
    position: "fixed", zIndex: "80", pointerEvents: "none", transformOrigin: "0 0", borderRadius: "8px", overflow: "hidden",
    left: `${a.left}px`, top: `${a.top}px`, width: `${a.width}px`, height: `${a.height}px`,
    boxShadow: "0 0 24px 4px color-mix(in srgb, var(--mood-1, var(--accent)) 70%, transparent)",
  });
  box.append(copy);
  document.body.append(box);
  ghost = box;
  if (art) art.style.visibility = "hidden";
  const flight = box.animate(
    [
      { transform: "translate(0, 0) scale(1) rotate(0deg)", opacity: 1 },
      { offset: 0.5, transform: `translate(${dx * 0.5}px, ${dy * 0.5 - 50}px) scale(${(1 + sx) / 2}, ${(1 + sy) / 2}) rotate(-5deg)`, opacity: 1 },
      { transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy}) rotate(0deg)`, opacity: to.fade ? 0 : 1 },
    ],
    { duration: FLIGHT_MS, easing: "cubic-bezier(0.35, 0.75, 0.25, 1)" },
  );
  const done = () => {
    box.remove();
    if (ghost === box) ghost = null;
    if (art) art.style.visibility = "";
  };
  flight.onfinish = () => {
    done();
    pulse();
  };
  flight.oncancel = done;
}
