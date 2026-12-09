<script lang="ts">
  import { onMount } from "svelte";
  import { GLOW, UPDATES_PER_SECOND, bassOf, breathe, drift, glowColor } from "./drift";
  import { stageLevels } from "./levels.svelte";
  import { GRAIN, type Ground } from "./theme";
  import type { RGB } from "./appearance";

  // Paints the room's ground behind the whole window and nothing else: `App.svelte` owns the
  // colors and hands them over. Four soft fields drift over the base color on a small canvas that
  // the window stretches, so one cheap layer stays smooth when scaled.
  let { ground, motion, reacts }: { ground: Ground; motion: "full" | "reduce"; reacts: boolean } = $props();

  /** The canvas is this many pixels wide, and as tall as the window's shape needs. */
  const WIDTH = 64;
  /** A new ground fades in over the old one for this long. */
  const FADE_MS = 2000;
  const color = ([r, g, b]: RGB, a: number) => `rgba(${r}, ${g}, ${b}, ${a})`;

  let canvas: HTMLCanvasElement;
  let box: HTMLDivElement;
  let grain = $state("");
  let hidden = $state(document.hidden);
  // `running` while the loop paints, `still` under reduced motion, `paused` while the window is hidden.
  let phase = $state<"running" | "still" | "paused">("still");
  // The ground on the canvas, and the one it replaces while the fade runs.
  let shown: Ground | null = null;
  let from: Ground | null = null;
  let fadeStart = 0;
  const listening = $derived(reacts && motion === "full" && !hidden);
  let glow = 0;
  let peakBass = 0;
  let latestBass = 0;

  function drawGround(ctx: CanvasRenderingContext2D, g: Ground, t: number, alpha: number) {
    const { width: w, height: h } = canvas;
    const vmax = Math.max(w, h) / 100;
    ctx.globalAlpha = alpha;
    ctx.fillStyle = color(g.base, 1);
    ctx.fillRect(0, 0, w, h);
    const moves = drift(t);
    g.fields.forEach((f, i) => {
      const x = (f.x + moves[i].dx) * w;
      const y = (f.y + moves[i].dy) * h;
      const grad = ctx.createRadialGradient(x, y, 0, x, y, 50 * vmax * f.size * moves[i].scale);
      for (const [at, a] of [[0, 1], [0.25, 0.8], [0.5, 0.45], [0.75, 0.15], [1, 0]]) grad.addColorStop(at, color(f.color, a));
      ctx.globalAlpha = alpha * f.alpha;
      ctx.fillStyle = grad;
      ctx.fillRect(0, 0, w, h);
    });
    if (glow > 0) {
      const [x, y] = [GLOW.x * w, GLOW.y * h];
      const grad = ctx.createRadialGradient(x, y, 0, x, y, GLOW.radius * vmax);
      const c = glowColor(g);
      grad.addColorStop(0, color(c, 1));
      grad.addColorStop(1, color(c, 0));
      ctx.globalAlpha = alpha * GLOW.alpha * glow;
      ctx.fillStyle = grad;
      ctx.fillRect(0, 0, w, h);
    }
    ctx.globalAlpha = 1;
  }

  function ease(dt: number) {
    if (glow === 0 && peakBass === 0) return;
    glow = breathe(glow, peakBass, dt);
    if (glow < 0.005 && peakBass === 0) glow = 0;
    peakBass = latestBass;
    box.dataset.glow = glow.toFixed(2);
  }

  /** Paints the fields as they sit at `t` seconds. `now` is the clock the fade runs on. */
  function paint(t: number, now: number) {
    const ctx = canvas.getContext("2d");
    if (!ctx || !shown) return;
    const height = Math.max(16, Math.round(WIDTH / (innerWidth / Math.max(1, innerHeight))));
    if (canvas.height !== height) canvas.height = height;
    // The frame's time can come a little before the fade's start, so clamp it at 0.
    const p = from ? Math.min(1, Math.max(0, (now - fadeStart) / FADE_MS)) : 1;
    if (from && p < 1) {
      drawGround(ctx, from, t, 1);
      drawGround(ctx, shown, t, p);
    } else {
      from = null;
      drawGround(ctx, shown, t, 1);
    }
  }

  // The old ground stays painted while the new one fades in. Reduced motion changes at once, and so
  // does a new theme, whose text colors change at once too. A ground that comes mid-fade fades in
  // from whichever of the two the canvas shows more of.
  $effect(() => {
    const next = ground;
    const now = performance.now();
    if (!shown || shown === next || motion === "reduce" || shown.theme !== next.theme) from = null;
    else if (!from || now - fadeStart >= FADE_MS / 2) from = shown;
    fadeStart = now;
    shown = next;
  });

  $effect(() => {
    if (!listening) return;
    const release = stageLevels.read();
    return () => {
      release();
      peakBass = latestBass = 0;
    };
  });
  $effect(() => {
    if (!listening) return;
    const frame = stageLevels.frame;
    latestBass = frame ? bassOf(frame.bands) : 0;
    peakBass = Math.max(peakBass, latestBass);
  });

  $effect(() => {
    void ground;
    if (motion === "reduce") {
      phase = "still";
      from = null;
      glow = 0;
      box.dataset.glow = "0.00";
      paint(0, performance.now());
      return;
    }
    if (hidden) {
      phase = "paused";
      return;
    }
    phase = "running";
    let raf = 0;
    let last = -Infinity;
    const frame = (now: number) => {
      raf = requestAnimationFrame(frame);
      if (!from && now - last < 1000 / UPDATES_PER_SECOND - 4) return;
      ease((now - last) / 1000);
      last = now;
      paint(now / 1000, now);
    };
    raf = requestAnimationFrame(frame);
    return () => cancelAnimationFrame(raf);
  });

  // A tile of faint noise over the canvas, made once, breaks up the gradients' banding.
  onMount(() => {
    const tile = document.createElement("canvas");
    tile.width = tile.height = 128;
    const ctx = tile.getContext("2d");
    if (!ctx) return;
    const noise = ctx.createImageData(128, 128);
    for (let i = 0; i < 128 * 128; i++) {
      const v = Math.random() < 0.5 ? 255 : 0;
      noise.data.set([v, v, v, Math.round(Math.random() * GRAIN * 255)], 4 * i);
    }
    ctx.putImageData(noise, 0, 0);
    grain = `url(${tile.toDataURL()})`;
  });
</script>

<svelte:document onvisibilitychange={() => (hidden = document.hidden)} />
<svelte:window onresize={() => { if (motion === "reduce") paint(0, performance.now()); }} />

<div class="backdrop" bind:this={box} data-testid="backdrop" data-drift={phase} data-glow="0.00" aria-hidden="true">
  <canvas bind:this={canvas} width={WIDTH} height="40"></canvas>
  <div class="grain" style:background-image={grain}></div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; z-index: 0; overflow: hidden; pointer-events: none; }
  canvas, .grain { position: absolute; inset: 0; width: 100%; height: 100%; }
  canvas { display: block; }
</style>
