<script lang="ts">
  // One member's alien in its saucer, drawn from the alien's eight choices and the saucer's five.
  // The alien is the app's own Avatar.svelte without its backdrop disc. The sky moves the saucer
  // and its arms each frame through `ship` and `arms`; nothing here runs a loop of its own.
  import Avatar from "../../../../../app/src/lib/Avatar.svelte";
  import { INK, SKIN_RGB, type Avatar as AvatarT, type Mood } from "../../../../../app/src/lib/avatar";
  import { DOME_RGB, LIGHT_RGB, PAINT_RGB, RAINBOW, type Saucer } from "./saucer";

  interface Props {
    avatar: AvatarT;
    saucer: Saucer;
    seed?: number;
    mood?: Mood;
    /** The element the sky turns and lifts for bobbing, hops and tricks. */
    ship?: HTMLDivElement;
    /** The two arms, left then right, which the sky swings to the beat. */
    arms?: SVGGElement[];
    glow?: HTMLDivElement;
  }
  let { avatar, saucer, seed = 0, mood = "idle", ship = $bindable(), arms = $bindable(), glow = $bindable() }: Props = $props();
  const armEls: SVGGElement[] = [];
  $effect(() => {
    arms = armEls;
  });

  const uid = $props.id();
  const paint = $derived(PAINT_RGB[saucer.paint]);
  const skin = $derived(SKIN_RGB[avatar.skin]);
  const dome = $derived(saucer.dome === "open" ? null : DOME_RGB[saucer.dome]);
  const light = (i: number) => (saucer.lights === "rainbow" ? RAINBOW[i % RAINBOW.length] : LIGHT_RGB[saucer.lights]);
  const glowRgb = $derived(saucer.lights === "rainbow" ? "#c084fc" : LIGHT_RGB[saucer.lights]);

  // The rim the lights and trim sit on, by hull.
  const RIM = { classic: { cy: 70, rx: 54, ry: 11 }, flat: { cy: 71, rx: 58, ry: 8 }, ringed: { cy: 72, rx: 36, ry: 13 }, pod: { cy: 72, rx: 40, ry: 12 } } as const;
  const rim = $derived(RIM[saucer.hull]);
  const lights = $derived(
    Array.from({ length: 7 }, (_, i) => {
      const a = (Math.PI * (i + 1)) / 8;
      return { x: 60 - Math.cos(a) * rim.rx * 0.82, y: rim.cy + Math.sin(a) * rim.ry * 0.45, c: light(i), d: `${(i * 0.14 + seed * 0.37) % 1.2}s` };
    }),
  );
  const top = $derived(saucer.dome === "open" ? 14 : 8);
</script>

<div class="ship" bind:this={ship}>
  <div class="glow" bind:this={glow} style:--glow={glowRgb}></div>
  <svg class="layer" viewBox="0 0 120 100" aria-hidden="true">
    {#if dome}
      <ellipse cx="60" cy="54" rx="31" ry="40" fill={dome} fill-opacity="0.22" />
    {/if}
    {#if saucer.hull === "ringed"}
      <ellipse cx="60" cy="72" rx="58" ry="10" fill="none" stroke={INK} stroke-width="7" />
      <ellipse cx="60" cy="72" rx="58" ry="10" fill="none" stroke={paint} stroke-width="3.5" stroke-opacity="0.9" />
    {/if}
  </svg>
  <div class="rider" style:top={`${top}px`}><Avatar {avatar} size={58} {seed} {mood} /></div>
  <svg class="layer" viewBox="0 0 120 100" aria-hidden="true">
    <defs>
      <clipPath id="{uid}-rim"><ellipse cx="60" cy={rim.cy} rx={rim.rx} ry={rim.ry} /></clipPath>
    </defs>
    <!-- Arms: shoulders low in the cockpit; the sky turns each one. -->
    {#each [44, 76] as sx, i (sx)}
      <g transform="translate({sx} 66)">
        <g class="arm" bind:this={armEls[i]} transform="rotate({i ? -20 : 20})">
          <path d="M0 0 L0 19" stroke={INK} stroke-width="7.5" stroke-linecap="round" />
          <path d="M0 0 L0 19" stroke={skin} stroke-width="4" stroke-linecap="round" />
          <circle cx="0" cy="21" r="4" fill={skin} stroke={INK} stroke-width="2" />
        </g>
      </g>
    {/each}
    {#if dome}
      <path d="M29 66 A31 40 0 0 1 91 66" fill="none" stroke={INK} stroke-width="2.5" />
      <path d="M40 34 A24 30 0 0 1 58 21" fill="none" stroke="#fff" stroke-opacity="0.7" stroke-width="3" stroke-linecap="round" />
    {/if}
    <g stroke={INK} stroke-linejoin="round">
      {#if saucer.hull === "classic"}
        <ellipse cx="60" cy="78" rx="30" ry="9" fill={paint} stroke-width="2.5" />
        <ellipse cx="60" cy="70" rx="54" ry="11" fill={paint} stroke-width="3" />
      {:else if saucer.hull === "flat"}
        <ellipse cx="60" cy="76" rx="18" ry="5" fill={paint} stroke-width="2.5" />
        <ellipse cx="60" cy="71" rx="58" ry="8" fill={paint} stroke-width="3" />
        <path d="M6 71 Q60 76 114 71" fill="none" stroke-width="1.5" stroke-opacity="0.5" />
      {:else if saucer.hull === "ringed"}
        <ellipse cx="60" cy="72" rx="36" ry="13" fill={paint} stroke-width="3" />
      {:else}
        <path d="M18 70 L6 82 L24 78 Z M102 70 L114 82 L96 78 Z" fill={paint} stroke-width="2.5" />
        <rect x="20" y="60" width="80" height="24" rx="12" fill={paint} stroke-width="3" />
      {/if}
    </g>
    <g clip-path="url(#{uid}-rim)">
      {#if saucer.trim === "stripe"}
        <rect x="0" y={rim.cy - 2.5} width="120" height="5" fill={INK} fill-opacity="0.75" />
      {:else if saucer.trim === "checks"}
        {#each Array.from({ length: 14 }, (_, i) => i) as i (i)}
          <rect x={4 + i * 8} y={rim.cy + (i % 2 ? 0 : -4)} width="4" height="4" fill={INK} fill-opacity="0.8" />
        {/each}
      {:else if saucer.trim === "flames"}
        <path d="M8 {rim.cy + 4} q8 -12 14 -4 q4 -10 10 -2 q4 -8 10 0 q-10 10 -34 6 Z" fill="#f97316" stroke={INK} stroke-width="1.2" />
      {:else if saucer.trim === "stars"}
        {#each [[22, -3], [40, 3], [80, 3], [98, -3]] as [x, y] (x)}
          <circle cx={x} cy={rim.cy + y} r="2" fill="#fff" stroke={INK} stroke-width="0.8" />
        {/each}
      {/if}
    </g>
    {#if saucer.hull === "ringed"}
      <path d="M2 72 A58 10 0 0 0 118 72" fill="none" stroke={INK} stroke-width="7" />
      <path d="M2 72 A58 10 0 0 0 118 72" fill="none" stroke={paint} stroke-width="3.5" />
    {/if}
    {#each lights as l, i (i)}
      <circle class="light" cx={l.x} cy={l.y} r="2.8" fill={l.c} stroke={INK} stroke-width="1" style:animation-delay={l.d} />
    {/each}
  </svg>
</div>

<style>
  .ship { position: relative; width: 120px; height: 100px; transform-origin: 60px 70px; will-change: transform; }
  .layer { position: absolute; inset: 0; width: 120px; height: 100px; overflow: visible; }
  .rider { position: absolute; left: 31px; width: 58px; height: 58px; }
  /* The rider has no backdrop: the dome is its sky. */
  .rider :global(svg.alien > g) { clip-path: none; }
  .rider :global(svg.alien > g > circle:first-child) { display: none; }
  .light { animation: chase 1.2s steps(2, jump-none) infinite; }
  @keyframes chase { 50% { fill-opacity: 0.35; } }
  .glow {
    position: absolute; left: 22px; top: 76px; width: 76px; height: 30px; border-radius: 50%;
    background: radial-gradient(closest-side, var(--glow), transparent); opacity: 0.35; will-change: opacity;
  }
  :global(:root[data-motion="reduce"]) .light { animation: none; }
</style>
