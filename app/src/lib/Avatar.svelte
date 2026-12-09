<script lang="ts">
  // A member's alien, drawn as SVG from its eight named options. Nothing here comes from a URL or
  // an image: an option the app does not know draws as the default one.
  import { BACKDROP_RGB, DEFAULT_AVATAR, INK, SKIN_RGB, describe, eyeSpots, safe, spiral, type Avatar, type Mood } from "./avatar";

  interface Props {
    avatar: Avatar;
    /** Width and height in CSS pixels. */
    size?: number;
    /** `idle` blinks now and then, `cheer` jumps, `dance` sways, `bob` nods gently along.
     * Data-motion="reduce" stills all four. */
    mood?: Mood;
    /** How far `dance` sways, as a multiple of the default sway: the member's Party step. */
    sway?: number;
    /** Names the picture for screen readers. Leave it out where the name beside it says who it is. */
    label?: string;
    /** Staggers the idle blink, so a list of aliens does not blink in step. */
    seed?: number;
    /** The alien alone, with no backdrop disc: a rider in a saucer's dome. */
    bare?: boolean;
  }
  let { avatar, size = 32, mood = "idle", sway = 1, label, seed = 0, bare = false }: Props = $props();

  const uid = $props.id();
  const a = $derived(safe(avatar ?? DEFAULT_AVATAR));
  const skin = $derived(SKIN_RGB[a.skin]);
  const bg = $derived(BACKDROP_RGB[a.backdrop]);
  const eyes = $derived(eyeSpots(a.eyes));
  const blink = $derived(`${-((seed * 1.7) % 6).toFixed(2)}s`);

  const HEADS: Record<Avatar["head"], string> = {
    round: "M50 24 A32 32 0 1 1 49.99 24 Z",
    egg: "M50 22 C70 22 80 48 80 62 C80 80 66 90 50 90 C34 90 20 80 20 62 C20 48 30 22 50 22 Z",
    bean: "M50 34 C74 30 88 44 86 62 C84 80 68 88 50 86 C32 88 16 80 14 62 C12 44 26 30 50 34 Z",
    bulb: "M50 18 C76 18 88 34 86 50 C84 62 72 66 68 74 C64 84 58 90 50 90 C42 90 36 84 32 74 C28 66 16 62 14 50 C12 34 24 18 50 18 Z",
    blob: "M50 24 C62 20 76 28 80 40 C86 50 84 60 82 68 C80 80 70 90 56 88 C48 92 36 90 28 84 C18 76 14 64 18 54 C16 42 24 30 34 28 C40 24 44 26 50 24 Z",
    square: "M30 26 H70 Q82 26 82 38 V76 Q82 88 70 88 H30 Q18 88 18 76 V38 Q18 26 30 26 Z",
  };
  const head = $derived(HEADS[a.head]);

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
</script>

<svg
  class="alien mood-{mood}"
  viewBox="0 0 100 100"
  width={size}
  height={size}
  role={label ? "img" : undefined}
  aria-label={label ? `${label}: ${describe(a)}` : undefined}
  aria-hidden={label ? undefined : "true"}
  focusable="false"
  data-mood={mood}
  style:--blink={blink}
  style:--sway={sway}
>
  <defs>
    <clipPath id="{uid}-disc"><circle cx="50" cy="50" r="50" /></clipPath>
    <clipPath id="{uid}-head"><path d={head} /></clipPath>
  </defs>
  <g clip-path={bare ? undefined : `url(#${uid}-disc)`}>
    {#if !bare}<circle cx="50" cy="50" r="50" fill={bg} />{/if}
    <g class="body">
      <!-- What grows on top sits behind the head, so the head hides its roots. -->
      <g class="top" fill={skin} stroke={INK} stroke-width="2.5" stroke-linejoin="round" stroke-linecap="round">
        {#if a.top === "antennae"}
          <!-- Each stalk is skin over ink, so it shows on a dark background as on a light one. -->
          <path d="M40 42 L30 11 M60 42 L70 11" fill="none" stroke-width="6" />
          <path d="M40 42 L30 11 M60 42 L70 11" fill="none" stroke={skin} stroke-width="2.5" />
          <circle cx="30" cy="11" r="5.5" /><circle cx="70" cy="11" r="5.5" />
        {:else if a.top === "antenna"}
          <path d="M50 42 L50 9" fill="none" stroke-width="6" />
          <path d="M50 42 L50 9" fill="none" stroke={skin} stroke-width="2.5" />
          <circle cx="50" cy="9" r="6" />
        {:else if a.top === "pointyEars"}
          <path d="M32 58 L3 24 L42 38 Z M68 58 L97 24 L58 38 Z" />
        {:else if a.top === "roundEars"}
          <circle cx="14" cy="46" r="12" /><circle cx="86" cy="46" r="12" />
          <circle cx="13" cy="46" r="5.5" fill={INK} fill-opacity="0.2" stroke="none" />
          <circle cx="87" cy="46" r="5.5" fill={INK} fill-opacity="0.2" stroke="none" />
        {:else if a.top === "fins"}
          <path d="M34 44 Q35 14 50 2 Q65 14 66 44 Z" />
          <path d="M43 34 Q46 18 50 9 M57 34 Q54 18 50 9" fill="none" stroke-width="1.5" />
        {/if}
      </g>
      <path class="head" d={head} fill={skin} stroke={INK} stroke-width="3" stroke-linejoin="round" />
      <g clip-path="url(#{uid}-head)">
        {#if a.extra === "spots"}
          <g fill={INK} fill-opacity="0.16">
            <circle cx="27" cy="62" r="5" /><circle cx="74" cy="66" r="4" /><circle cx="62" cy="32" r="3.5" />
            <circle cx="36" cy="34" r="2.5" /><circle cx="58" cy="84" r="3" />
          </g>
        {:else if a.extra === "freckles"}
          <g fill={INK} fill-opacity="0.55">
            <circle cx="27" cy="61" r="1.4" /><circle cx="31" cy="64" r="1.4" /><circle cx="24" cy="65" r="1.4" />
            <circle cx="73" cy="61" r="1.4" /><circle cx="69" cy="64" r="1.4" /><circle cx="76" cy="65" r="1.4" />
          </g>
        {:else if a.extra === "blush"}
          <g fill="#f43f5e" fill-opacity="0.45">
            <ellipse cx="26" cy="64" rx="6.5" ry="3.5" /><ellipse cx="74" cy="64" rx="6.5" ry="3.5" />
          </g>
        {/if}
      </g>
      {#if a.extra === "horn"}
        <path d="M43 41 Q47 24 50 10 Q53 24 57 41 Z" fill="#fff7ed" stroke={INK} stroke-width="2.5" stroke-linejoin="round" />
        <path d="M45.5 33 L54.5 31 M47 25 L53 23.5" stroke={INK} stroke-width="1.5" stroke-linecap="round" />
      {/if}
      <g class="eyes">
        {#each eyes as e, i (i)}
          <g class="eye">
            {#if a.look === "dot"}
              <circle cx={e.x} cy={e.y} r={e.r * 0.6} fill={INK} />
              <circle cx={e.x + e.r * 0.2} cy={e.y - e.r * 0.2} r={e.r * 0.18} fill="#fff" />
            {:else}
              <circle cx={e.x} cy={e.y} r={e.r} fill="#fff" stroke={INK} stroke-width="2" />
              {#if a.look === "googly"}
                <circle cx={e.x + e.r * 0.25} cy={e.y + e.r * 0.2} r={e.r * 0.5} fill={INK} />
                <circle cx={e.x + e.r * 0.38} cy={e.y + e.r * 0.05} r={e.r * 0.14} fill="#fff" />
              {:else if a.look === "sleepy"}
                <circle cx={e.x} cy={e.y + e.r * 0.3} r={e.r * 0.45} fill={INK} />
                <path d="M{e.x - e.r} {e.y} A{e.r} {e.r} 0 0 1 {e.x + e.r} {e.y} Z" fill={skin} stroke={INK} stroke-width="2" stroke-linejoin="round" />
              {:else if a.look === "starry"}
                <polygon points={star(e.x, e.y, e.r * 0.78)} fill="#facc15" stroke={INK} stroke-width="1.2" stroke-linejoin="round" />
              {:else if a.look === "spiral"}
                <path d={spiral(e.x, e.y, e.r * 0.8)} fill="none" stroke={INK} stroke-width="1.6" stroke-linecap="round" />
              {/if}
            {/if}
          </g>
        {/each}
      </g>
      <g class="mouth" stroke={INK} stroke-width="3" stroke-linecap="round" stroke-linejoin="round">
        {#if a.mouth === "smile"}
          <path d="M38 69 Q50 81 62 69" fill="none" />
        {:else if a.mouth === "grin"}
          <path d="M34 67 Q50 87 66 67 Z" fill="#fff" stroke-width="2.5" />
          <path d="M43 69 L43.5 76 M50 69 L50 78.5 M57 69 L56.5 76" stroke-width="1.5" />
        {:else if a.mouth === "ooh"}
          <ellipse cx="50" cy="73" rx="5" ry="6.5" fill={INK} stroke="none" />
        {:else if a.mouth === "fangs"}
          <path d="M42 73.4 L44.5 80.5 L47 74.8 Z M58 73.4 L55.5 80.5 L53 74.8 Z" fill="#fff" stroke-width="1.5" />
          <path d="M36 70 Q50 80 64 70" fill="none" />
        {:else if a.mouth === "tongue"}
          <path d="M37 67 Q50 85 63 67 Z" fill={INK} stroke-width="2.5" />
          <path d="M44 74.5 Q50 87 56 74.5 Q50 77 44 74.5 Z" fill="#fb7185" stroke="none" />
        {:else if a.mouth === "zigzag"}
          <path d="M35 71 L41 66 L47 72 L53 66 L59 72 L65 66" fill="none" stroke-width="2.5" />
        {/if}
      </g>
    </g>
  </g>
</svg>

<style>
  .alien { display: block; flex: none; overflow: visible; }
  .body, .top { transform-box: view-box; }
  .body { transform-origin: 50px 92px; }
  .top { transform-origin: 50px 44px; }
  .eye { transform-box: fill-box; transform-origin: center; }

  /* Idle: a blink every 6 s, each alien at its own moment. */
  .mood-idle .eye { animation: blink 6s infinite; animation-delay: var(--blink, 0s); }
  @keyframes blink {
    0%, 95%, 100% { transform: scaleY(1); }
    97% { transform: scaleY(0.1); }
  }

  /* Cheer: hops with a squash, and what grows on top wiggles. */
  .mood-cheer .body { animation: cheer 0.7s ease-in-out infinite; }
  .mood-cheer .top { animation: wiggle 0.35s ease-in-out infinite alternate; }
  @keyframes cheer {
    0%, 100% { transform: translateY(0) scale(1, 1); }
    35% { transform: translateY(-10px) scale(0.96, 1.05); }
    60% { transform: translateY(0) scale(1.06, 0.94); }
  }
  @keyframes wiggle {
    from { transform: rotate(-8deg); }
    to { transform: rotate(8deg); }
  }

  /* Dance: sways side to side on the beat of a calm song. */
  .mood-dance .body { animation: dance 0.9s ease-in-out infinite; }
  .mood-dance .eye { animation: blink 1.8s infinite; }
  @keyframes dance {
    0%, 100% { transform: translateX(calc(-4px * var(--sway, 1))) rotate(calc(-10deg * var(--sway, 1))); }
    50% { transform: translateX(calc(4px * var(--sway, 1))) rotate(calc(10deg * var(--sway, 1))); }
  }

  /* Bob: a gentle nod along, smaller than the dance. */
  .mood-bob .body { animation: bob 1.1s ease-in-out infinite; }
  @keyframes bob {
    0%, 100% { transform: translateY(0) rotate(-2deg); }
    50% { transform: translateY(-2px) rotate(2deg); }
  }

  :global(:root[data-motion="reduce"]) .alien * { animation: none !important; }
</style>
