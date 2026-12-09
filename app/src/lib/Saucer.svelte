<script lang="ts">
  // One alien in its saucer, in a 120 x 100 box. Back to front: beam and cow, glow, dome, rider
  // (alien and arms), dome rim, hull, trim, lights; then the props of the moves, hidden until used.
  // The markup holds what a saucer looks like; `apply` writes what it does this frame from a
  // `Pose` (pose.ts), through attributes and the CSSOM, which the app's CSP allows. It writes only
  // what changed since the last frame. A move's props, such as Triple Clone's copies, exist only
  // while the move plays: a `<use>` restyles with everything it copies. The picture is decoration:
  // the sky hides it from screen readers, and the maker names it in words.
  import Avatar from "./Avatar.svelte";
  import StageMark from "./StageMark.svelte";
  import { INK, SKIN_RGB, safe, type Avatar as Alien } from "./avatar";
  import { clamp01, type Pose } from "./pose";
  import { DOME_RGB, LIGHT_RGB, PAINT_RGB, RAINBOW, RIM, type Saucer } from "./saucer";
  import type { MarkId } from "./marks";

  interface Props {
    avatar: Alien;
    saucer: Saucer;
    /** Staggers the lights and the blink, so a row of saucers does not flash in step. */
    seed?: number;
    /** The on-stage mark the rider wears, or null for none. */
    mark?: MarkId | null;
  }
  let { avatar, saucer, seed = 0, mark = null }: Props = $props();

  const uid = $props.id();
  const a = $derived(safe(avatar));
  const paint = $derived(PAINT_RGB[saucer.paint]);
  const skin = $derived(SKIN_RGB[a.skin]);
  const dome = $derived(saucer.dome === "open" ? null : DOME_RGB[saucer.dome]);
  const rainbow = $derived(saucer.lights === "rainbow");
  const glowColor = $derived(saucer.lights === "rainbow" ? "#c084fc" : LIGHT_RGB[saucer.lights]);
  const rim = $derived(RIM[saucer.hull]);
  const riderTop = $derived(dome ? 8 : 14);
  const lightAt = (i: number) => (rainbow ? RAINBOW[i % RAINBOW.length] : LIGHT_RGB[saucer.lights as Exclude<Saucer["lights"], "rainbow">]);
  const lights = $derived(
    Array.from({ length: 7 }, (_, i) => {
      const t = (Math.PI * (i + 1)) / 8;
      return { x: 60 - Math.cos(t) * rim.rx * 0.82, y: rim.cy + Math.sin(t) * rim.ry * 0.45, fill: lightAt(i), delay: (i * 0.14 + seed * 0.37) % 1.2 };
    }),
  );
  const CHECKS = Array.from({ length: 14 }, (_, i) => i);
  const STARS = [[22, -3], [40, 3], [80, 3], [98, -3]] as const;
  const SPARKS = [[14, 38, 6], [108, 44, 5], [22, 94, 5], [100, 92, 6], [60, 4, 5]] as const;

  /** A five-pointed star around (cx, cy). */
  function star(cx: number, cy: number, r: number): string {
    const pts: string[] = [];
    for (let i = 0; i < 10; i++) {
      const rr = i % 2 ? r * 0.45 : r;
      const t = (Math.PI / 5) * i - Math.PI / 2;
      pts.push(`${(cx + rr * Math.cos(t)).toFixed(2)},${(cy + rr * Math.sin(t)).toFixed(2)}`);
    }
    return pts.join(" ");
  }

  // The parts `apply` moves. Plain variables: nothing in the markup reads them.
  let ship: SVGSVGElement;
  let rider: SVGGElement;
  let body: SVGGElement;
  let hide: SVGGElement;
  let glow: SVGEllipseElement;
  let beam: SVGPolygonElement;
  let cow: SVGGElement;
  let ring: SVGEllipseElement;
  let nova: SVGCircleElement;
  let spark: SVGGElement;
  let confetti: SVGGElement;
  let hole: SVGGElement;
  let disk: SVGEllipseElement;
  let disco: SVGGElement;
  let cord: SVGLineElement;
  let ball: SVGGElement;
  let spots: SVGGElement;
  let meteor: SVGGElement;
  let streak: SVGGElement;
  let trail: SVGGElement;
  const domes: SVGGElement[] = [];
  const arms: SVGGElement[] = [];
  const bits: SVGRectElement[] = [];
  const orbits: SVGPathElement[] = [];
  let clones: SVGUseElement[] = [];

  const seen = new Map<string, string>();
  /** Sets an attribute when it changed since the last frame. */
  function put(name: string, el: Element | undefined, attr: string, v: string): void {
    if (!el) return;
    const key = `${name}.${attr}`;
    if (seen.get(key) === v) return;
    seen.set(key, v);
    el.setAttribute(attr, v);
  }
  const f1 = (v: number) => v.toFixed(1);
  const f2 = (v: number) => v.toFixed(2);

  /**
   * Draws the saucer in pose `P`. `k` is the saucer's scale, `bank` how far it leans into its
   * flight in degrees, `rest` the glow under it when the pose sets none, and `flip` whether the
   * speed trail points the other way.
   */
  export function apply(P: Pose, k: number, bank: number, rest: number, flip: boolean): void {
    const shipTransform = `translate(${f1(P.dx)}px, ${f1(P.dy)}px) rotate(${f1(bank + P.rot)}deg) scale(${(k * P.sx).toFixed(3)}, ${(k * P.sy).toFixed(3)})`;
    if (seen.get("ship.t") !== shipTransform) {
      seen.set("ship.t", shipTransform);
      ship.style.transform = shipTransform;
    }
    const opacity = P.alpha < 1 ? f2(P.alpha) : "";
    if (seen.get("ship.o") !== opacity) {
      seen.set("ship.o", opacity);
      ship.style.opacity = opacity;
    }
    put("rider", rider, "transform", `translate(${f1(P.rx)} ${f1(P.ry)}) rotate(${f1(P.rr)} 60 45) translate(60 45) scale(${P.rs.toFixed(3)}) translate(-60 -45)`);
    domes.forEach((d, i) => put(`dome${i}`, d, "transform", `translate(0 ${f1(P.domeY)}) rotate(${f1(P.domeR)} 60 30)`));
    const [l, r] = P.arms ?? [20, 20];
    put("arm0", arms[0], "transform", `rotate(${f1(l)})`);
    put("arm1", arms[1], "transform", `rotate(${f1(-r)})`);
    put("glow", glow, "opacity", f2(P.glow ?? rest));
    put("beam", beam, "opacity", f2(P.beam));
    put("cow", cow, "opacity", f2(P.cow));
    put("cow", cow, "transform", `translate(0 ${f1(P.cowY)}) rotate(${P.cowR.toFixed(0)} 60 160)`);
    put("ring", ring, "rx", f1(P.ring * 50));
    put("ring", ring, "ry", f1(P.ring * 12));
    put("ring", ring, "opacity", f2(P.ringA));
    put("nova", nova, "r", f1(P.nova * 90));
    put("nova", nova, "opacity", f2(P.novaA));
    put("spark", spark, "opacity", f2(P.spark));
    put("confetti", confetti, "opacity", P.confetti < 0 ? "0" : f2(clamp01(1.6 - P.confetti)));
    if (P.confetti >= 0)
      bits.forEach((bit, i) => {
        const ang = -Math.PI / 2 + (i - 4.5) * 0.3, v = 70 + (i % 3) * 16, t = P.confetti;
        bit.setAttribute("transform", `translate(${f1(60 + Math.cos(ang) * v * t)} ${f1(36 + Math.sin(ang) * v * t + 60 * t * t)}) rotate(${(i * 40 + t * 300).toFixed(0)})`);
      });
    put("body", body, "transform", `translate(${f1(P.bx)} ${f1(P.by)}) rotate(${f1(P.br)} 60 70) translate(60 70) scale(${(P.bs * P.bsx).toFixed(3)} ${P.bs.toFixed(3)}) translate(-60 -70)`);
    put("body", body, "opacity", f2(P.ba));
    put("hide", hide, "clip-path", P.duck ? `url(#d${uid})` : "none");
    put("hole", hole, "opacity", f2(clamp01(P.hole * 3)));
    put("hole", hole, "transform", `translate(60 128) scale(${P.hole.toFixed(3)}) translate(-60 -128)`);
    put("disk", disk, "stroke-dashoffset", P.holeR.toFixed(0));
    orbits.forEach((o, i) => {
      put(`orbit${i}`, o, "opacity", f2(clamp01(P.orbit * 2)));
      put(`orbit${i}`, o, "transform", `rotate(-18 60 70) translate(60 70) scale(${P.orbit.toFixed(3)}) translate(-60 -70)`);
      put(`orbit${i}`, o, "stroke-dashoffset", P.orbitT.toFixed(0));
    });
    // Triple Clone's copies exist only while it plays.
    if (P.clone > 0 && !clones.length)
      clones = [0, 1].map(() => {
        const u = document.createElementNS("http://www.w3.org/2000/svg", "use");
        u.setAttribute("href", `#m${uid}`);
        body.after(u);
        return u;
      });
    if (!P.clone && clones.length) {
      clones.forEach((u) => u.remove());
      clones = [];
    }
    clones.forEach((u, i) => {
      u.setAttribute("opacity", f2(0.85 * P.clone));
      u.setAttribute("transform", `translate(${f1((i ? 1 : -1) * 74 * P.clone)} ${f1(-6 * P.clone)})`);
    });
    put("disco", disco, "opacity", P.disco > 0 ? "1" : "0");
    put("cord", cord, "y2", f1(80 + 44 * P.disco));
    put("ball", ball, "transform", `translate(0 ${f1(44 * P.disco)}) rotate(${P.discoR.toFixed(0)} 60 92)`);
    put("spots", spots, "opacity", f2(P.spots));
    put("spots", spots, "transform", `rotate(${(P.discoR * 0.5).toFixed(0)})`);
    put("meteor", meteor, "opacity", P.meteor >= 0 ? "1" : "0");
    put("meteor", meteor, "transform", `translate(${f1(P.mx)} ${f1(P.my)}) scale(${P.mSide} 1)`);
    put("streak", streak, "opacity", f2(P.streak));
    put("streak", streak, "transform", P.streakUp ? "translate(0 140) scale(1 -1)" : "");
    put("trail", trail, "opacity", f2(P.trail));
    put("trail", trail, "transform", flip ? "translate(120 0) scale(-1 1)" : "");
  }
</script>

<svg bind:this={ship} class="ship" viewBox="0 0 120 100" aria-hidden="true" focusable="false">
  <defs>
    <radialGradient id="g{uid}"><stop offset="0" stop-color={glowColor} /><stop offset="1" stop-color={glowColor} stop-opacity="0" /></radialGradient>
    <linearGradient id="b{uid}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color={glowColor} stop-opacity="0.85" /><stop offset="1" stop-color={glowColor} stop-opacity="0" /></linearGradient>
    <clipPath id="r{uid}"><ellipse cx="60" cy={rim.cy} rx={rim.rx} ry={rim.ry} /></clipPath>
    <clipPath id="d{uid}"><rect x="-300" y="-600" width="720" height={600 + rim.cy} /></clipPath>
  </defs>
  <polygon bind:this={beam} points="44,80 76,80 102,176 18,176" fill="url(#b{uid})" opacity="0" />
  <g bind:this={cow} opacity="0">
    <g transform="translate(60 160)" stroke={INK} stroke-width="1.6" stroke-linecap="round">
      <path d="M-8 6 v6 M-3 6 v6 M3 6 v6 M8 6 v6" stroke-width="2.2" />
      <ellipse rx="12" ry="7.5" fill="#fff" />
      <circle cx="-4" cy="-2" r="2.8" fill={INK} stroke="none" /><circle cx="5" cy="2.5" r="2.2" fill={INK} stroke="none" />
      <path d="M11 -9 l-2 -3.5 M16 -9 l1 -3.5" />
      <ellipse cx="14" cy="-4" rx="5.5" ry="4.5" fill="#fff" /><ellipse cx="17" cy="-2.6" rx="2.6" ry="2" fill="#fda4af" stroke="none" />
    </g>
  </g>
  <ellipse bind:this={ring} cx="60" cy="104" rx="0" ry="0" fill="none" stroke={glowColor} stroke-width="3" opacity="0" />
  <g bind:this={hole} opacity="0">
    <ellipse cx="60" cy="128" rx="58" ry="17" fill="url(#g{uid})" />
    <ellipse bind:this={disk} cx="60" cy="128" rx="44" ry="11" fill="none" stroke={glowColor} stroke-width="5" stroke-dasharray="16 9" />
    <ellipse cx="60" cy="128" rx="27" ry="7" fill="#05010f" stroke="#a78bfa" stroke-width="2" />
  </g>
  <path bind:this={orbits[0]} d="M-22 70 A82 17 0 0 1 142 70" fill="none" stroke={glowColor} stroke-width="5" stroke-dasharray="4 6" stroke-linecap="round" opacity="0" />
  <g id="m{uid}" bind:this={body}>
    <ellipse bind:this={glow} cx="60" cy="91" rx="38" ry="14" fill="url(#g{uid})" opacity="0.35" />
    {#if dome}<g bind:this={domes[0]}><ellipse cx="60" cy="54" rx="31" ry="40" fill={dome} fill-opacity="0.22" /></g>{/if}
    {#if saucer.hull === "ringed"}
      <ellipse cx="60" cy="72" rx="58" ry="10" fill="none" stroke={INK} stroke-width="7" />
      <ellipse cx="60" cy="72" rx="58" ry="10" fill="none" stroke={paint} stroke-width="3.5" />
    {/if}
    <g bind:this={hide}>
      <g bind:this={rider}>
        <g transform="translate(31 {riderTop})">
          {#if mark}
            <!-- The mark's layers reach past the alien's box, so the box lets them show. -->
            <foreignObject width="58" height="58" overflow="visible"><StageMark avatar={a} size={58} {seed} {mark} ground="var(--surface)" bare /></foreignObject>
          {:else}
            <Avatar avatar={a} size={58} {seed} bare />
          {/if}
        </g>
        {#each [44, 76] as x, i (x)}
          <g transform="translate({x} 66)">
            <g bind:this={arms[i]} transform="rotate({i ? -20 : 20})">
              <path d="M0 0 L0 19" stroke={INK} stroke-width="7.5" stroke-linecap="round" />
              <path d="M0 0 L0 19" stroke={skin} stroke-width="4" stroke-linecap="round" />
              <circle cx="0" cy="21" r="4" fill={skin} stroke={INK} stroke-width="2" />
            </g>
          </g>
        {/each}
      </g>
    </g>
    {#if dome}
      <g bind:this={domes[1]}>
        <path d="M29 66 A31 40 0 0 1 91 66" fill="none" stroke={INK} stroke-width="2.5" />
        <path d="M40 34 A24 30 0 0 1 58 21" fill="none" stroke="#fff" stroke-opacity="0.7" stroke-width="3" stroke-linecap="round" />
      </g>
    {/if}
    <g stroke={INK} stroke-linejoin="round">
      {#if saucer.hull === "classic"}
        <ellipse cx="60" cy="78" rx="30" ry="9" fill={paint} stroke-width="2.5" /><ellipse cx="60" cy="70" rx="54" ry="11" fill={paint} stroke-width="3" />
      {:else if saucer.hull === "flat"}
        <ellipse cx="60" cy="76" rx="18" ry="5" fill={paint} stroke-width="2.5" /><ellipse cx="60" cy="71" rx="58" ry="8" fill={paint} stroke-width="3" />
        <path d="M6 71 Q60 76 114 71" fill="none" stroke-width="1.5" stroke-opacity="0.5" />
      {:else if saucer.hull === "ringed"}
        <ellipse cx="60" cy="72" rx="36" ry="13" fill={paint} stroke-width="3" />
      {:else}
        <path d="M18 70 L6 82 L24 78 Z M102 70 L114 82 L96 78 Z" fill={paint} stroke-width="2.5" /><rect x="20" y="60" width="80" height="24" rx="12" fill={paint} stroke-width="3" />
      {/if}
    </g>
    <g clip-path="url(#r{uid})">
      {#if saucer.trim === "stripe"}
        <rect x="0" y={rim.cy - 2.5} width="120" height="5" fill={INK} fill-opacity="0.75" />
      {:else if saucer.trim === "checks"}
        {#each CHECKS as i (i)}<rect x={4 + i * 8} y={rim.cy + (i % 2 ? 0 : -4)} width="4" height="4" fill={INK} fill-opacity="0.8" />{/each}
      {:else if saucer.trim === "flames"}
        <path d="M8 {rim.cy + 4} q8 -12 14 -4 q4 -10 10 -2 q4 -8 10 0 q-10 10 -34 6 Z" fill="#f97316" stroke={INK} stroke-width="1.2" />
      {:else if saucer.trim === "stars"}
        {#each STARS as [x, y] (x)}<circle cx={x} cy={rim.cy + y} r="2" fill="#fff" stroke={INK} stroke-width="0.8" />{/each}
      {/if}
    </g>
    {#if saucer.hull === "ringed"}
      <path d="M2 72 A58 10 0 0 0 118 72" fill="none" stroke={INK} stroke-width="7" />
      <path d="M2 72 A58 10 0 0 0 118 72" fill="none" stroke={paint} stroke-width="3.5" />
    {/if}
    {#each lights as l, i (i)}
      <circle class="light" cx={l.x.toFixed(1)} cy={l.y.toFixed(1)} r="2.8" fill={l.fill} stroke={INK} stroke-width="1" style:animation-delay="{l.delay.toFixed(2)}s" />
    {/each}
  </g>
  <path bind:this={orbits[1]} d="M-22 70 A82 17 0 0 0 142 70" fill="none" stroke={glowColor} stroke-width="5" stroke-dasharray="4 6" stroke-linecap="round" opacity="0" />
  <g bind:this={disco} opacity="0">
    <line bind:this={cord} x1="60" y1="80" x2="60" y2="80" stroke={INK} stroke-width="1.5" />
    <g bind:this={ball}>
      <circle cx="60" cy="92" r="12" fill="#e5e7eb" stroke={INK} stroke-width="1.8" />
      <path d="M48 88 H72 M48 96 H72 M54 81 V103 M60 80 V104 M66 81 V103" stroke="#94a3b8" stroke-width="1" /><circle cx="55" cy="87" r="2.2" fill="#fff" />
    </g>
    <g transform="translate(60 112) scale(1 0.36)">
      <g bind:this={spots}>
        {#each RAINBOW as col, i (i)}<circle cx={(Math.cos((i * Math.PI) / 3) * 72).toFixed(1)} cy={(Math.sin((i * Math.PI) / 3) * 72).toFixed(1)} r="9" fill={col} />{/each}
      </g>
    </g>
  </g>
  <g bind:this={meteor} opacity="0">
    <path d="M0 0 L-60 -22 M0 0 L-54 -4 M0 0 L-44 -34" stroke="#fdba74" stroke-width="4" stroke-linecap="round" stroke-opacity="0.85" />
    <circle r="12" fill="#a8a29e" stroke={INK} stroke-width="2" /><circle cx="-3" cy="-2.5" r="3.2" fill="#57534e" /><circle cx="5" cy="4" r="2" fill="#57534e" />
  </g>
  <g bind:this={streak} opacity="0" stroke={glowColor} stroke-linecap="round"><path d="M46 88 V168 M74 88 V168" stroke-width="3" /><path d="M60 92 V210" stroke-width="5" /></g>
  <circle bind:this={nova} cx="60" cy="62" r="0" fill="none" stroke={glowColor} stroke-width="5" opacity="0" />
  <g bind:this={spark} opacity="0" fill="#fff" stroke={INK} stroke-width="0.8">
    {#each SPARKS as [x, y, r] (x)}<polygon points={star(x, y, r)} />{/each}
  </g>
  <g bind:this={confetti} opacity="0">
    {#each RAINBOW.concat(RAINBOW.slice(0, 4)) as col, i (i)}<rect bind:this={bits[i]} x="-2.5" y="-1.5" width="5" height="3" fill={col} />{/each}
  </g>
  <g bind:this={trail} opacity="0" stroke={glowColor} stroke-width="3" stroke-linecap="round"><path d="M-30 60 H4 M-46 70 H2 M-30 80 H8" /></g>
</svg>

<style>
  .ship { position: absolute; inset: 0; width: 120px; height: 100px; overflow: visible; transform-origin: 60px 70px; }
  .light { animation: chase 1.2s steps(2, jump-none) infinite; }
  @keyframes chase { 50% { fill-opacity: 0.35; } }
  :global(:root[data-motion="reduce"]) .light { animation: none; }
</style>
