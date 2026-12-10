<script lang="ts">
  // Friends at work in a menu that covers their room. The host's board says which member has which
  // menu open, and nothing in it. Each such member's alien flies from their card to the control that
  // opens that menu on this screen, hovers beside it and scans it, then flies home when the menu
  // closes. With reduced motion it shows there at once, as a still badge with a still scan, and with
  // "Park the aliens" it shows there at once and scans as usual. Your own
  // alien works over your own open menu instead (`MyMenuAlien`).
  import { onMount, untrack } from "svelte";
  import { store } from "./store.svelte";
  import { findMember } from "./util";
  import { motion } from "./motion.svelte";
  import { FLY_MS, MENU_LABEL, crowd, easeInOutCubic, menuSpots, spread, type MenuName, type Pt } from "./lasers";
  import { alienAt, center, firstShown, pointOn } from "./screen";
  import WorkingAlien from "./WorkingAlien.svelte";
  import { decode } from "./look";

  interface Visitor { idx: number; menu: MenuName; leaving: boolean; from: Pt; t0: number }
  type Edge = { x1: number; x2: number; y: number };

  let visitors = $state<Visitor[]>([]);
  let now = $state(performance.now());
  /** Moves on scroll, resize and each new state, so the spots are measured again. */
  let layout = $state(0);

  /** No flight across the window: the alien shows at its place at once. */
  const jump = $derived(motion.reduce || store.settings.parkAliens);

  const others = $derived(
    new Map(store.busy.filter((b) => b.member !== store.view?.me && findMember(store.view, b.member)).map((b) => [b.member, b.menu])),
  );

  /** Where the alien hovers by its control, clear of the aliens in `taken`, and the control's edge it
   * scans. */
  function spotOf(v: Visitor, taken: Pt[]): { at: Pt; edge: Edge; key: Element } | null {
    for (const sel of menuSpots(v.menu, v.idx)) {
      const el = firstShown([...document.querySelectorAll(sel)]);
      if (!el) continue;
      const hit = pointOn(el, center);
      if (!hit) continue;
      const b = hit.box;
      const half = Math.min(60, Math.max(20, (b.r - b.l) / 2));
      const cx = (b.l + b.r) / 2;
      // Above when the alien and its tag fit, else below.
      const above = b.t >= 84;
      const y = above ? b.t - 40 : b.b + 40;
      const free = (x: number) => x >= 24 && x <= innerWidth - 24 && taken.every((p) => Math.abs(p.x - x) >= 44 || Math.abs(p.y - y) >= 44);
      const x = [0, 1, 2, 3, 4, 5, 6].map((i) => cx + spread(i)).find(free) ?? Math.min(innerWidth - 24, Math.max(24, cx));
      return { at: { x, y }, edge: { x1: cx - half, x2: cx + half, y: above ? b.t - 1 : b.b + 1 }, key: el };
    }
    return null;
  }

  const placed = $derived.by(() => {
    void layout;
    const t = now;
    const taken: Pt[] = [];
    return visitors.map((v) => {
      const k = jump ? 1 : Math.min(1, (t - v.t0) / FLY_MS);
      let to: Pt;
      let edge: Edge | null = null;
      let key: Element | null = null;
      if (v.leaving) to = alienAt(v.idx, true) ?? v.from;
      else {
        const spot = spotOf(v, taken);
        to = spot?.at ?? v.from;
        if (spot) {
          taken.push(spot.at);
          key = spot.key;
          if (k >= 1) edge = spot.edge;
        }
      }
      const e = easeInOutCubic(k);
      return { v, key, at: { x: v.from.x + (to.x - v.from.x) * e, y: v.from.y + (to.y - v.from.y) * e }, edge };
    });
  });

  /** One tag per control, on the first alien there, so tags never pile up. */
  const tags = $derived.by(() => {
    const by = new Map<Element, number[]>();
    for (const p of placed) if (p.key) by.set(p.key, [...(by.get(p.key) ?? []), p.v.idx]);
    const out = new Map<number, string>();
    for (const idxs of by.values()) out.set(idxs[0], crowd(idxs.map((i) => findMember(store.view, i)?.name ?? "")));
    return out;
  });

  /** Where a visitor is drawn now. */
  const here = (idx: number) => placed.find((p) => p.v.idx === idx)?.at;

  $effect(() => {
    const busy = others;
    untrack(() => {
      const t = performance.now();
      const next: Visitor[] = [];
      for (const v of visitors) {
        const menu = busy.get(v.idx);
        if (!findMember(store.view, v.idx)) {
          delete store.away[v.idx];
          continue;
        }
        if (menu && (v.leaving || menu !== v.menu)) next.push({ ...v, menu, leaving: false, from: here(v.idx) ?? v.from, t0: t });
        else if (!menu && !v.leaving) next.push({ ...v, leaving: true, from: here(v.idx) ?? v.from, t0: t });
        else next.push(v);
      }
      for (const [idx, menu] of busy) {
        if (next.some((v) => v.idx === idx)) continue;
        const home = alienAt(idx, true);
        if (!home) continue;
        next.push({ idx, menu, leaving: false, from: home, t0: t });
        store.away[idx] = true;
      }
      visitors = next;
      wake();
    });
  });

  let frame = 0;
  function wake() {
    if (!frame) frame = requestAnimationFrame(step);
  }
  function step(t: number) {
    frame = 0;
    now = t;
    const landed = visitors.filter((v) => v.leaving && (jump || t - v.t0 >= FLY_MS));
    if (landed.length) {
      for (const v of landed) delete store.away[v.idx];
      visitors = visitors.filter((v) => !landed.includes(v));
    }
    if (visitors.some((v) => v.leaving || t - v.t0 < FLY_MS)) wake();
  }

  // Once they hover, the spots move only with the page: measure again when it scrolls, resizes or
  // shows a new state, and once a second for anything else that shifts it.
  const relayout = () => untrack(() => layout++);
  $effect(() => {
    void store.view;
    void store.toasts.length;
    relayout();
  });
  onMount(() => {
    addEventListener("scroll", relayout, { capture: true, passive: true });
    addEventListener("resize", relayout);
    const tick = setInterval(relayout, 1000);
    return () => {
      removeEventListener("scroll", relayout, { capture: true });
      removeEventListener("resize", relayout);
      clearInterval(tick);
      cancelAnimationFrame(frame);
      for (const v of visitors) delete store.away[v.idx];
    };
  });
</script>

{#each placed as p (p.v.idx)}
  {@const m = findMember(store.view, p.v.idx)}
  {#if m}
    {@const names = tags.get(m.idx)}
    <WorkingAlien look={decode(m.look, m.avatar)} seed={m.idx} at={p.at} edge={p.edge} tag={names === undefined ? null : { name: names, menu: MENU_LABEL[p.v.menu] }} member={m.idx} under={store.settings.aliensOffControls} />
  {/if}
{/each}
