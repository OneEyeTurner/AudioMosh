<script lang="ts">
  // The aliens' sky: every member's saucer flying over the room's background, click-through. One
  // animation frame moves them all: `flight.ts` drifts, steers and bounces them, `groove.ts` turns
  // the stage levels into hops, arm moves and tricks. Nothing travels: each app flies every saucer
  // from the member list it already has. Reduced motion parks them; a hidden window stops the loop.
  import { untrack } from "svelte";
  import { fade } from "svelte/transition";
  import { listen } from "@tauri-apps/api/event";
  import { store } from "../../../../../app/src/lib/store.svelte";
  import Icon from "../../../../../app/src/lib/Icon.svelte";
  import ReactionPop from "../../../../../app/src/lib/ReactionPop.svelte";
  import Saucer from "./Saucer.svelte";
  import { fromAlien, type Saucer as SaucerT } from "./saucer";
  import { bandParking, openSky, parking, skyShare, step, type Airspace, type Craft, type Rect, type World } from "./flight";
  import { Groove, TRICK_MS, armAngles, armsFor, trickOn, trickPose, type Trick } from "./groove";

  interface Props {
    airspace: Airspace;
    /** A member's own saucer, or null when it sent none. */
    saucerOf: (idx: number) => SaucerT | null;
    /** Stands in for the window being hidden. */
    hidden?: boolean;
    /** Reports once a second: frames drawn, the loop's own time per frame, and the open sky. */
    onstats?: (s: { fps: number; loopMs: number; sky: number }) => void;
  }
  let { airspace, saucerOf, hidden = false, onstats }: Props = $props();

  const v = $derived(store.view);
  const members = $derived(v?.members ?? []);
  const dancing = $derived(store.stagePlaying && !store.stagePaused);

  const root = document.documentElement;
  let reduce = $state(root.dataset.motion === "reduce");
  let visible = $state(document.visibilityState === "visible");
  $effect(() => {
    const mo = new MutationObserver(() => (reduce = root.dataset.motion === "reduce"));
    mo.observe(root, { attributes: true, attributeFilter: ["data-motion"] });
    const onVis = () => (visible = document.visibilityState === "visible");
    document.addEventListener("visibilitychange", onVis);
    return () => {
      mo.disconnect();
      document.removeEventListener("visibilitychange", onVis);
    };
  });
  const paused = $derived(hidden || !visible);

  // A long room flies smaller saucers.
  const k = $derived(members.length <= 6 ? 0.8 : members.length <= 10 ? 0.68 : 0.58);

  // What the loop touches every frame lives outside Svelte's state: a frame writes styles only.
  type Live = { craft: Craft; trick: Trick | null; trickAt: number; hop: number; parked: boolean };
  const live = new Map<number, Live>();
  const els: Record<number, HTMLDivElement> = {};
  const ships: Record<number, HTMLDivElement> = {};
  const arms: Record<number, SVGGElement[]> = {};
  const glows: Record<number, HTMLDivElement> = {};
  const talks: Record<number, HTMLElement> = {};
  let world: World = { bounds: { x: 0, y: 0, w: innerWidth, h: innerHeight }, panels: [], sky: [], airspace: "overlay", lanes: 1 };
  let skyFrac = 0;

  let seedRand = 7;
  const rand = () => ((seedRand = (seedRand * 16807) % 2147483647) - 1) / 2147483646;

  function rectOf(e: Element): Rect {
    const r = e.getBoundingClientRect();
    return { x: r.left, y: r.top, w: r.width, h: r.height };
  }
  function measure() {
    const body = document.querySelector(".room .body");
    const header = document.querySelector(".room .header");
    if (!body) return;
    const b = rectOf(body);
    let bounds: Rect = b;
    if (airspace === "band" && header) {
      const h = rectOf(header);
      // The name tags hang under the saucers: keep them inside the band too.
      bounds = { x: 0, y: h.y + h.h, w: innerWidth, h: Math.max(60, b.y - (h.y + h.h) - 14) };
    }
    const panels = [...body.querySelectorAll(".page .card")].map(rectOf).filter((p) => p.y < b.y + b.h && p.y + p.h > b.y && p.w > 0);
    const r = 50 * k;
    const sky = airspace === "band" ? openSky(bounds, [], r) : openSky(bounds, panels, r);
    world = { bounds, panels, sky, airspace, lanes: members.length };
    skyFrac = skyShare(bounds, sky);
    for (const l of live.values()) l.craft.until = 0; // pick a spot in the new sky
    if (reduce) park();
  }

  function park() {
    const spots = world.airspace === "band" ? bandParking(members.length, world, 50 * k) : parking(members.length, world, 50 * k);
    members.forEach((m, i) => {
      const l = live.get(m.idx);
      if (!l) return;
      l.craft.x = spots[i].x;
      l.craft.y = spots[i].y;
      l.parked = true;
    });
    draw(performance.now(), false);
  }

  // Keep one craft per member: a newcomer flies in from above the sky.
  $effect(() => {
    const ids = new Set(members.map((m) => m.idx));
    untrack(() => {
      for (const id of live.keys()) if (!ids.has(id)) live.delete(id);
      members.forEach((m, i) => {
        const lane = (i + 0.5) / members.length;
        if (live.has(m.idx)) {
          const c = live.get(m.idx)!.craft;
          c.r = 50 * k;
          c.lane = lane;
          return;
        }
        const b = world.bounds;
        const x = b.x + lane * b.w;
        live.set(m.idx, { craft: { x, y: b.y - 40, vx: 0, vy: 90, r: 50 * k, seed: m.idx, tx: x, ty: b.y + 80, until: 0, lane }, trick: null, trickAt: 0, hop: 0, parked: false });
      });
    });
  });

  $effect(() => {
    void airspace;
    void k;
    void members.length;
    void reduce;
    root.dataset.airspace = airspace;
    // Wait for the layout the airspace makes, then measure it.
    const id = requestAnimationFrame(() => measure());
    const ro = new ResizeObserver(() => measure());
    const body = document.querySelector(".room .body");
    if (body) {
      ro.observe(body);
      for (const c of body.querySelectorAll(".page .card")) ro.observe(c);
    }
    const onScroll = () => measure();
    body?.addEventListener("scroll", onScroll, { passive: true });
    addEventListener("resize", onScroll);
    return () => {
      cancelAnimationFrame(id);
      ro.disconnect();
      body?.removeEventListener("scroll", onScroll);
      removeEventListener("resize", onScroll);
    };
  });

  // The stage levels each member already measures.
  let levels: number[] | null = null;
  let fresh = false;
  $effect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    void listen<number[]>("stage://levels", (e) => {
      levels = e.payload;
      fresh = true;
    }).then((f) => (gone ? f() : (off = f)));
    return () => {
      gone = true;
      off?.();
    };
  });
  const groove = new Groove();
  let beat = { energy: 0, bass: 0, hit: false, count: 0, drop: false };
  let lastHit = 0;

  function draw(now: number, moving: boolean) {
    const kk = k;
    for (const m of members) {
      // Someone reconnecting sits still: they cannot hear the song.
      const groovy = moving && dancing && !m.away;
      const l = live.get(m.idx);
      const el = els[m.idx];
      if (!l || !el) continue;
      const c = l.craft;
      let dx = 0, dy = 0, turn = 0, sx = 1;
      if (moving) {
        dy = Math.sin(now / 900 + c.seed * 1.3) * 4;
        if (l.trick) {
          const p = (now - l.trickAt) / TRICK_MS[l.trick];
          if (p >= 1) l.trick = null;
          else if (p > 0) {
            const t = trickPose(l.trick, p);
            dx = t.dx;
            // A trick near the top of the sky goes down instead, so it never leaves the sky.
            dy += c.y - 50 * kk + t.dy < world.bounds.y ? -t.dy : t.dy;
            turn = t.turn;
            sx = t.sx;
          }
        }
        l.hop *= 0.86;
        dy -= l.hop;
      }
      const bank = moving ? Math.max(-12, Math.min(12, c.vx * 0.15)) : 0;
      el.style.transform = `translate3d(${(c.x - 60 * kk).toFixed(1)}px, ${(c.y - 62 * kk).toFixed(1)}px, 0)`;
      const ship = ships[m.idx];
      if (ship) ship.style.transform = `translate(${dx.toFixed(1)}px, ${dy.toFixed(1)}px) rotate(${(bank + turn).toFixed(1)}deg) scale(${(kk * sx).toFixed(3)}, ${kk})`;
      const a = arms[m.idx];
      if (a?.[0] && a[1]) {
        const [left, right] = groovy ? armAngles(armsFor(beat.energy, beat.count, c.seed), now - lastHit, now, c.seed) : [20, 20];
        a[0].setAttribute("transform", `rotate(${left.toFixed(1)})`);
        a[1].setAttribute("transform", `rotate(${(-right).toFixed(1)})`);
      }
      const g = glows[m.idx];
      if (g) g.style.opacity = groovy ? (0.25 + beat.bass * 0.65).toFixed(2) : "0.3";
      const t = talks[m.idx];
      if (t) {
        // Above the saucer when the bubble fits under the sky's top, else beside it, so a bubble
        // never leaves the sky for the header or the window's edge.
        const b = world.bounds;
        const top = c.y - 52 * kk + dy;
        let place = "above", ax = Math.max(b.x + 100, Math.min(b.x + b.w - 100, c.x)), ay = top;
        if (top - 46 < b.y) {
          place = c.x + 50 * kk + 200 < b.x + b.w ? "right" : "left";
          ax = place === "right" ? c.x + 46 * kk : c.x - 46 * kk;
          ay = Math.max(b.y + 4, c.y - 30 * kk + dy);
        }
        t.style.transform = `translate3d(${ax.toFixed(1)}px, ${ay.toFixed(1)}px, 0)`;
        if (t.dataset.place !== place) t.dataset.place = place;
      }
      if (airspace === "overlay") {
        const over = world.panels.some((p) => c.x > p.x && c.x < p.x + p.w && c.y > p.y && c.y < p.y + p.h);
        if (el.dataset.over !== String(over)) el.dataset.over = String(over);
      }
    }
  }

  // The loop: only while something can move and someone can see it.
  $effect(() => {
    if (paused || reduce) return;
    untrack(() => {
      for (const l of live.values()) l.parked = false;
    });
    let raf = 0;
    let last = performance.now();
    let frames = 0, spent = 0, since = last;
    const frame = (now: number) => {
      const t0 = performance.now();
      if (fresh && levels) {
        fresh = false;
        beat = groove.feed(levels, now);
        if (beat.hit && dancing) {
          lastHit = now;
          for (const m of members) {
            const l = live.get(m.idx);
            if (!l || m.away) continue;
            l.hop = 5 + beat.bass * 9;
            const tr = trickOn(beat.count, l.craft.seed);
            if (tr && !l.trick) [l.trick, l.trickAt] = [tr, now];
          }
        }
        if (beat.drop && dancing)
          members.forEach((m, i) => {
            const l = live.get(m.idx);
            if (l && !m.away) [l.trick, l.trickAt] = ["flip", now + i * 70];
          });
      }
      step([...live.values()].map((l) => l.craft), (now - last) / 1000, now, world, rand);
      last = now;
      draw(now, true);
      frames++;
      spent += performance.now() - t0;
      if (now - since >= 1000) {
        onstats?.({ fps: Math.round((frames * 1000) / (now - since)), loopMs: spent / Math.max(1, frames), sky: skyFrac });
        frames = 0;
        spent = 0;
        since = now;
      }
      raf = requestAnimationFrame(frame);
    };
    raf = requestAnimationFrame(frame);
    return () => cancelAnimationFrame(raf);
  });
  $effect(() => {
    if (reduce) requestAnimationFrame(() => park());
  });

  const bubbleOf = (idx: number) => store.board.bubbles.find((b) => b.from === idx);
  const saucer = (idx: number) => saucerOf(idx) ?? fromAlien(members.find((m) => m.idx === idx)!.avatar);
</script>

<!-- What a screen reader gets instead of the sky: who is here. The chat log reads out what they say. -->
<ul class="sr-only" aria-label="Aliens in the room">
  {#each members as m (m.idx)}
    <li>{m.name}{m.idx === v?.host ? ", host" : ""}{m.idx === v?.me ? ", you" : ""}{m.away ? ", reconnecting" : ""}</li>
  {/each}
</ul>

<div class="sky" data-airspace={airspace} data-paused={paused} aria-hidden="true" style:--k={k}>
  {#each members as m (m.idx)}
    <div class="craft" bind:this={els[m.idx]} class:away={m.away} transition:fade={{ duration: 300 }}>
      <Saucer avatar={m.avatar} saucer={saucer(m.idx)} seed={m.idx} mood={m.lovesCurrent ? "dance" : "idle"} bind:ship={ships[m.idx]} bind:arms={arms[m.idx]} bind:glow={glows[m.idx]} />
      <div class="tag" class:me={m.idx === v?.me}>
        <span class="trunc"><bdi>{m.name}</bdi></span>
        {#if m.idx === v?.host}<span class="mark host" title="Host"><Icon name="crown" size={10} /></span>{/if}
        {#if m.idx === v?.me}<span class="mark you">You</span>{/if}
      </div>
      <div class="pops">
        {#each store.board.pops.filter((p) => p.from === m.idx) as p, i (p.id)}<ReactionPop pop={p} index={i} />{/each}
      </div>
    </div>
  {/each}
</div>

<div class="talk" data-paused={paused} aria-hidden="true" style:--k={k}>
  {#each members as m (m.idx)}
    {@const b = bubbleOf(m.idx)}
    {#if b}
      <div class="anchor" bind:this={talks[m.idx]}>
        {#key b.id}<p class="bubble" class:auto={b.auto} transition:fade={{ duration: 150 }}><bdi>{b.text}</bdi></p>{/key}
      </div>
    {/if}
  {/each}
</div>

<style>
  .sky, .talk { position: fixed; inset: 0; pointer-events: none; overflow: hidden; }
  /* Overlay flies over the panels; behind and band fly under them, over the window's own ground. */
  .sky[data-airspace="overlay"] { z-index: 30; }
  .sky[data-airspace="behind"], .sky[data-airspace="band"] { z-index: 0; }
  .talk { z-index: 31; }
  :global(:root[data-airspace="behind"] .room), :global(:root[data-airspace="band"] .room) { position: relative; z-index: 1; }
  /* 128 px on a 720 px window, down to 84 px on the smallest (520 px). */
  :global(:root[data-airspace="band"] .room .body) { margin-top: clamp(84px, 18vh, 128px); }
  .craft { position: absolute; left: 0; top: 0; width: calc(120px * var(--k)); height: calc(100px * var(--k)); will-change: transform; transition: opacity 400ms; }
  .craft.away { opacity: 0.45; filter: grayscale(0.8); }
  .craft:global([data-over="true"]) { opacity: 0.4; }
  .craft :global(.ship) { position: absolute; left: 0; top: 0; transform-origin: 0 0; }
  .tag {
    position: absolute; left: 50%; top: calc(100% + 4px); transform: translateX(-50%);
    display: inline-flex; align-items: center; gap: 4px; max-width: calc(170px * var(--k)); padding: 1px 7px;
    font-size: 11px; font-weight: 600; line-height: 16px; white-space: nowrap;
    color: var(--text); background: color-mix(in srgb, var(--surface) 82%, transparent);
    border: 1px solid var(--border); border-radius: 999px;
  }
  .tag.me { border-color: var(--accent); }
  .mark { display: inline-flex; flex: none; }
  .mark.host { color: var(--amber-text); }
  .mark.you { color: var(--accent-text); font-size: 10px; letter-spacing: 0.02em; }
  .pops { position: absolute; left: 30%; top: 0; width: 40%; height: 60%; }
  .anchor { position: absolute; left: 0; top: 0; width: 0; height: 0; will-change: transform; }
  .bubble {
    position: absolute; left: 0; bottom: 0; transform: translateX(-50%);
    width: max-content; max-width: 200px; padding: 5px 10px;
    font-size: 12.5px; line-height: 1.3; font-weight: 500; overflow-wrap: anywhere; text-align: center;
    max-height: calc(4 * 1.3em + 10px); overflow: hidden;
    color: var(--text); background: var(--surface); border: 1px solid var(--accent);
    border-radius: 12px; box-shadow: var(--shadow);
  }
  .bubble::after {
    content: ""; position: absolute; left: calc(50% - 5px); bottom: -6px; width: 10px; height: 10px;
    background: var(--surface); border-right: 1px solid var(--accent); border-bottom: 1px solid var(--accent); transform: rotate(45deg);
  }
  .bubble.auto { border-style: dashed; font-style: italic; }
  .anchor:global([data-place="right"]) .bubble, .anchor:global([data-place="left"]) .bubble { bottom: auto; top: 0; border-radius: 12px; }
  .anchor:global([data-place="right"]) .bubble { transform: none; border-top-left-radius: 3px; }
  .anchor:global([data-place="left"]) .bubble { left: auto; right: 0; transform: none; border-top-right-radius: 3px; }
  .anchor:global([data-place="right"]) .bubble::after, .anchor:global([data-place="left"]) .bubble::after { display: none; }
  [data-paused="true"] :global(*), [data-paused="true"] :global(*::before), [data-paused="true"] :global(*::after) { animation-play-state: paused !important; }
</style>
