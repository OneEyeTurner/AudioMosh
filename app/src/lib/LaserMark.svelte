<script lang="ts">
  // The mark a shot leaves where it hit, drawn around `at` in viewport pixels. It pops in, its hot
  // violet part cools in half a second, and the whole mark fades out by `MARK_MS`. The room's
  // overlay and Settings' previews both draw with it.
  import { MARK_MS, easeOutCubic, noise, type LaserImpact, type Pt } from "./lasers";

  let { impact, at, age, seed }: { impact: LaserImpact; at: Pt; age: number; seed: number } = $props();
  const uid = $props.id();

  const opacity = $derived(age < 350 ? 1 : Math.max(0, 1 - (age - 350) / (MARK_MS - 350)));
  const hot = $derived(Math.max(0, 1 - age / 500));
  const pop = $derived(0.6 + 0.4 * easeOutCubic(age / 120));
  const n = (i: number) => noise(seed, i);

  const specks = $derived([0, 1, 2, 3, 4, 5, 6].map((i) => {
    const a = i * 0.9 + seed;
    const r = 12 + 6 * n(i);
    return { x: Math.cos(a) * r, y: Math.sin(a) * r, r: 1.1 + (i % 2) * 0.7 };
  }));
  const cracks = $derived([0, 1, 2, 3, 4, 5].map((i) => {
    const a = i * 1.047 + n(i) * 0.5;
    const r2 = 10 + (i % 3) * 2;
    const r3 = 15 + 5 * n(i + 6);
    const b = a + (i % 2 ? 1 : -1) * 0.35;
    return `M${Math.cos(a) * 5} ${Math.sin(a) * 5}L${Math.cos(a) * r2} ${Math.sin(a) * r2}L${Math.cos(b) * r3} ${Math.sin(b) * r3}`;
  }));
  // Sparkle: stars thrown out a little way, each twinkling at its own beat.
  const stars = $derived([0, 1, 2, 3, 4, 5].map((i) => {
    const a = i * 1.047 + n(i) * 0.8;
    const r = (8 + 10 * n(i + 3)) * (0.55 + 0.45 * easeOutCubic(age / 320));
    const s = (2.6 + 3.2 * n(i + 9)) * Math.max(0.2, 0.7 + 0.3 * Math.cos(age / 70 + i * 1.7));
    return { x: Math.cos(a) * r, y: Math.sin(a) * r, s, spin: age / 9 + i * 30 };
  }));
  const star = (s: number) => `M0 ${-s}Q0 0 ${s} 0Q0 0 0 ${s}Q0 0 ${-s} 0Q0 0 0 ${-s}Z`;
  // Ripple: three rings, one after another, spreading and thinning like a drop in water.
  const rings = $derived([0, 1, 2].map((j) => {
    const k = Math.max(0, Math.min(1, (age - j * 150) / 900));
    return { r: 4 + 20 * easeOutCubic(k), w: 0.4 + 2.4 * (1 - k), o: age < j * 150 ? 0 : 1 - k, first: j === 0 };
  }));
  // Goo: a lumpy splat with drops around it, and a drip that runs down a little.
  const blob = $derived.by(() => {
    const pts = Array.from({ length: 9 }, (_, k) => {
      const a = (k / 9) * Math.PI * 2;
      const r = 8.5 + 3.5 * n(k + 12);
      return { x: Math.cos(a) * r, y: Math.sin(a) * r };
    });
    // Smooth through the midpoints, each point a control point.
    const mid = (i: number) => ({ x: (pts[i].x + pts[(i + 1) % 9].x) / 2, y: (pts[i].y + pts[(i + 1) % 9].y) / 2 });
    let path = `M${mid(8).x.toFixed(2)} ${mid(8).y.toFixed(2)}`;
    for (let i = 0; i < 9; i++) path += `Q${pts[i].x.toFixed(2)} ${pts[i].y.toFixed(2)} ${mid(i).x.toFixed(2)} ${mid(i).y.toFixed(2)}`;
    return path + "Z";
  });
  const drops = $derived([0, 1, 2, 3].map((i) => {
    const a = i * 1.57 + n(i + 30) * 1.2 - 0.6;
    const r = 14 + 5 * n(i + 34);
    return { x: Math.cos(a) * r, y: Math.sin(a) * r, r: 1.3 + 1.5 * n(i + 38) };
  }));
  const drip = $derived(10 * easeOutCubic(age / 800));
</script>

<g class="mark" data-impact={impact} transform="translate({at.x} {at.y})" {opacity}>
  <defs>
    <radialGradient id="{uid}-soot">
      <stop offset="0" class="stop-soot" />
      <stop offset="0.6" class="stop-soot" stop-opacity="0.5" />
      <stop offset="1" class="stop-soot" stop-opacity="0" />
    </radialGradient>
  </defs>
  <g transform="scale({pop})">
    {#if impact === "soot"}
      <circle r="14" fill="url(#{uid}-soot)" />
      <circle class="ash" r="9" fill="none" stroke-width="2" stroke-dasharray="5 3" />
      {#each specks as s, i (i)}<circle class="f-ash" cx={s.x} cy={s.y} r={s.r} />{/each}
      <circle class="f-glow core" r="9" fill-opacity="0.35" stroke-width="2" opacity={hot} />
    {:else if impact === "burn"}
      <circle r="8" fill="url(#{uid}-soot)" />
      <circle class="ash" r="11" fill="none" stroke-width="3.2" />
      <circle class="core" r="11" fill="none" stroke-width="3.6" opacity={hot} />
      <circle class="glow" r="15" fill="none" stroke-width="5" opacity={Math.max(0, 0.45 - age / 900)} />
    {:else if impact === "crack"}
      <circle r="6" fill="url(#{uid}-soot)" />
      {#each cracks as c, i (i)}<path class="ash" d={c} fill="none" stroke-width="2" />{/each}
      <circle class="f-core glow" r="6" stroke-width="3" opacity={hot} />
    {:else if impact === "sparkle"}
      <circle class="f-glow" r={10 * hot + 2} opacity={0.3 * hot + 0.1} />
      {#each stars as s, i (i)}
        <path class={i % 2 ? "f-glow core" : "f-core glow"} d={star(s.s)} transform="translate({s.x} {s.y}) rotate({s.spin})" stroke-width="0.8" />
      {/each}
      <path class="f-core" d={star(4 + 2 * hot)} />
    {:else if impact === "ripple"}
      <circle class="ash" r="9" fill="none" stroke-width="1.4" stroke-dasharray="2 3" />
      <circle class="f-ash" r="2.4" />
      {#each rings as ring, i (i)}
        <circle class={ring.first ? "core" : "glow"} r={ring.r} fill="none" stroke-width={ring.w} opacity={ring.o} />
      {/each}
      <circle class="f-core" r="3.4" opacity={hot} />
    {:else}
      {#each drops as s, i (i)}<circle class="f-glow" cx={s.x} cy={s.y} r={s.r} />{/each}
      <path class="goo" d="M1.5 6 L1.5 {6 + drip}" stroke-width="3.4" />
      <circle class="f-glow" cx="1.5" cy={6 + drip} r={2 + drip / 10} />
      <path class="f-glow edge" d={blob} stroke-width="1.4" fill-opacity="0.92" />
      <ellipse class="f-core" cx="-3" cy="-3.4" rx="3.2" ry="1.8" transform="rotate(-30 -3 -3.4)" opacity={0.55 + 0.3 * hot} />
    {/if}
  </g>
</g>

<style>
  .ash { stroke: var(--scorch); }
  .f-ash { fill: var(--scorch); }
  .glow { stroke: var(--laser-glow); }
  .core { stroke: var(--laser-core); }
  .edge { stroke: var(--laser-edge); }
  .f-glow { fill: var(--laser-glow); }
  .f-core { fill: var(--laser-core); }
  .goo { fill: none; stroke: var(--laser-glow); stroke-linecap: round; }
  .stop-soot { stop-color: var(--scorch-core); }
</style>
