<script lang="ts">
  // One laser shot, drawn in SVG units that are viewport pixels. The room's overlay and Settings'
  // previews both draw with it. `t` is the time since it fired: the head traces the route from the
  // alien to the target, eased out with no overshoot, the traced path stays until the impact and
  // then fades, and the target flashes. The colors are the laser tokens in `app.css`.
  import { FADE_MS, along, easeOutCubic, noise, pathD, route, traced, type LaserType, type Pt } from "./lasers";

  interface Props {
    type: LaserType;
    from: Pt;
    to: Pt;
    /** Keeps each shot's jags, sparks and ticks the same from frame to frame. */
    seed: number;
    t: number;
    /** How long the head takes to reach the target. */
    flight: number;
  }
  let { type, from, to, seed, t, flight }: Props = $props();
  const uid = $props.id();

  /** The flash at the target after the impact. */
  const FLASH_MS = 260;

  const strands = $derived(route(type, from, to, seed, t));
  const hit = $derived(t >= flight);
  const p = $derived(easeOutCubic(t / flight));
  const since = $derived(t - flight);
  const fade = $derived(hit ? Math.max(0, 1 - since / FADE_MS) : 1);
  const paths = $derived(strands.map((s) => traced(s, p)));
  const main = $derived(paths[0]);
  const head = $derived(main[main.length - 1]);
  const len = $derived(Math.hypot(to.x - from.x, to.y - from.y) || 1);
  const ux = $derived((to.x - from.x) / len);
  const uy = $derived((to.y - from.y) / len);
  /** A point `k` px back from the head, along a straight route. */
  const back = (k: number): Pt => ({ x: head.x - ux * Math.min(k, len * p), y: head.y - uy * Math.min(k, len * p) });
  const d = $derived(paths.map((s) => pathD(s)));

  const flicker = $derived(Math.floor(t / 55) % 2 ? 0.7 : 1);
  const hum = $derived(0.85 + 0.15 * Math.sin(t / 9));

  /** Comet: sparks it drops as it passes, drifting off its line. */
  const SPARK_MS = 420;
  const sparks = $derived.by(() => {
    if (type !== "comet") return [];
    const out: { x: number; y: number; r: number; o: number }[] = [];
    for (let i = 0; i < 7; i++) {
      const f = (i + 0.4 + 0.3 * noise(seed, i)) / 7.2;
      const passed = flight * (1 - Math.cbrt(1 - f));
      const age = t - passed;
      if (age < 0 || age > SPARK_MS) continue;
      const k = age / SPARK_MS;
      const side = (noise(seed, i + 20) - 0.5) * 2;
      out.push({
        x: from.x + (to.x - from.x) * f - uy * side * age * 0.05 - ux * age * 0.02,
        y: from.y + (to.y - from.y) * f + ux * side * age * 0.05 - uy * age * 0.02,
        r: 0.6 + 1.6 * (1 - k),
        o: 1 - k,
      });
    }
    return out;
  });

  /** Beads: one every 13 px of the traced path, each growing in as the head lays it. */
  const beads = $derived.by(() => {
    if (type !== "beads") return [];
    const run = len * p;
    return along(main, 13).map((b, i) => ({ ...b, r: 2.7 * easeOutCubic((run - i * 13) / 22), alt: i % 2 === 1 }));
  });

  /** A four-pointed sparkle around (0, 0). */
  const star = (s: number) => `M0 ${-s}Q0 0 ${s} 0Q0 0 0 ${s}Q0 0 ${-s} 0Q0 0 0 ${-s}Z`;
</script>

<g class="shot" data-type={type} data-from={`${Math.round(from.x)},${Math.round(from.y)}`}>
  {#if t < 120}
    <circle class="f-glow" cx={from.x} cy={from.y} r={4 + t / 20} opacity={0.6 * (1 - t / 120)} />
  {/if}
  <g opacity={fade}>
    {#if type === "bolt"}
      {@const tail = back(56)}
      <path class="case" d={d[0]} stroke-width="3.4" opacity="0.6" />
      <path class="glow" d={d[0]} stroke-width="1.4" opacity="0.8" />
      {#if !hit}
        <line class="glow" x1={tail.x} y1={tail.y} x2={head.x} y2={head.y} stroke-width="8" opacity="0.35" />
        <line class="case" x1={tail.x} y1={tail.y} x2={head.x} y2={head.y} stroke-width="5.6" />
        <line class="core" x1={tail.x} y1={tail.y} x2={head.x} y2={head.y} stroke-width="2.6" />
        <circle class="f-case" cx={head.x} cy={head.y} r="4.8" />
        <circle class="f-core" cx={head.x} cy={head.y} r="3.2" />
      {/if}
    {:else if type === "beam"}
      <path class="glow" d={d[0]} stroke-width={11 * fade} opacity="0.28" />
      <path class="case" d={d[0]} stroke-width={3 * fade + 3.6} />
      <path class="core" d={d[0]} stroke-width={3 * fade + 0.4} opacity={hum} />
      <circle class="f-glow" cx={from.x} cy={from.y} r="5" opacity="0.5" />
      {#if !hit}<circle class="f-core" cx={head.x} cy={head.y} r={5 + 1.6 * Math.sin(t / 15)} />{/if}
    {:else if type === "zap"}
      <path class="glow" d={d[0]} stroke-width="7" opacity="0.35" />
      <path class="case" d={d[0]} stroke-width="5" />
      <path class="core" d={d[0]} stroke-width="2" opacity={flicker} />
      {#if !hit}
        <path class="f-core glow" d={star(7)} transform="translate({head.x} {head.y}) rotate({(t / 3) % 90})" stroke-width="1.4" />
      {/if}
    {:else if type === "ribbon"}
      {#each d as s, i (i)}<path class="case" d={s} stroke-width="4.4" />{/each}
      <path class="glow" d={d[1]} stroke-width="2.4" />
      <path class="core" d={d[0]} stroke-width="2" />
      {#if !hit}
        <rect class="f-core glow" x="-3.6" y="-3.6" width="7.2" height="7.2" transform="translate({head.x} {head.y}) rotate(45)" stroke-width="2" />
      {/if}
    {:else if type === "comet"}
      <path class="glow dots" d={d[0]} stroke-width="3" />
      {#each sparks as s, i (i)}<circle class="f-core" cx={s.x} cy={s.y} r={s.r} opacity={s.o} />{/each}
      {#if !hit}
        {@const tail = back(92)}
        <defs>
          <linearGradient id="{uid}-tail" gradientUnits="userSpaceOnUse" x1={head.x} y1={head.y} x2={tail.x} y2={tail.y}>
            <stop offset="0" class="stop-core" />
            <stop offset="0.35" class="stop-glow" stop-opacity="0.7" />
            <stop offset="1" class="stop-glow" stop-opacity="0" />
          </linearGradient>
        </defs>
        <polygon points="{head.x - uy * 6},{head.y + ux * 6} {head.x + uy * 6},{head.y - ux * 6} {tail.x},{tail.y}" fill="url(#{uid}-tail)" />
        <circle class="f-glow" cx={head.x} cy={head.y} r="10" opacity="0.35" />
        <circle class="f-case" cx={head.x} cy={head.y} r="6.4" />
        <circle class="f-core" cx={head.x} cy={head.y} r="4.6" />
      {/if}
    {:else if type === "beads"}
      {#each beads as b, i (i)}
        {#if b.r > 0.2}
          <circle class="f-case" cx={b.x} cy={b.y} r={b.r + 1.4} />
          <circle class={b.alt ? "f-glow" : "f-core"} cx={b.x} cy={b.y} r={b.r} />
        {/if}
      {/each}
      {#if !hit}
        <circle class="f-glow" cx={head.x} cy={head.y} r="8" opacity="0.35" />
        <circle class="f-case" cx={head.x} cy={head.y} r="5.4" />
        <circle class="f-core" cx={head.x} cy={head.y} r="4" />
      {/if}
    {:else}
      <path class="glow" d={d[0]} stroke-width="8" opacity="0.3" />
      <path class="case" d={d[0]} stroke-width="5" />
      <path class="glow" d={d[0]} stroke-width="2.6" />
      <path class="core pulse" d={d[0]} stroke-width="2.6" stroke-dashoffset={-t / 3} />
      {#if !hit}
        <circle class="core" cx={head.x} cy={head.y} r="5.4" stroke-width="2" fill="none" />
        <circle class="f-core" cx={head.x} cy={head.y} r="2.6" />
      {/if}
    {/if}
  </g>
  {#if hit && since < FLASH_MS}
    {@const k = since / FLASH_MS}
    <circle class="core" cx={to.x} cy={to.y} r={4 + k * 16} stroke-width="2" fill="none" opacity={1 - k} />
    {#if type !== "beam"}
      {#each [0, 1, 2, 3, 4] as i (i)}
        {@const a = i * 1.257 + seed}
        {@const r0 = 5 + since / 30}
        <line class="glow" x1={to.x + Math.cos(a) * r0} y1={to.y + Math.sin(a) * r0} x2={to.x + Math.cos(a) * (r0 + 7)} y2={to.y + Math.sin(a) * (r0 + 7)} stroke-width="1.6" opacity={1 - k} />
      {/each}
    {/if}
  {/if}
</g>

<style>
  path, line { fill: none; stroke-linecap: round; stroke-linejoin: round; }
  .glow { stroke: var(--laser-glow); }
  .case { stroke: var(--laser-case); }
  .core { stroke: var(--laser-core); }
  .f-glow { fill: var(--laser-glow); }
  .f-case { fill: var(--laser-case); }
  .f-core { fill: var(--laser-core); }
  .stop-core { stop-color: var(--laser-core); }
  .stop-glow { stop-color: var(--laser-glow); }
  /* Comet: the path it traced, as a trail of fine dots. */
  .dots { stroke-dasharray: 0.1 8; opacity: 0.85; }
  /* Arc: pulses of light that run along the curve to the target. */
  .pulse { stroke-dasharray: 6 10; }
</style>
