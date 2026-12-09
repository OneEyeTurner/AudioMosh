<script lang="ts">
  // A member's alien, drawn as SVG from its look. Nothing here comes from a URL or an image, and
  // no markup is built from text: every option is drawn by the template below. The first options of
  // each list are 0.4.0's, drawn as they always were. Back to front: the background disc and its
  // style, what grows on top, the head, its pattern, face marks, eyes, glasses, mouth, neck piece
  // and hat.
  import type { Mood } from "./avatar";
  import { INK, describe, palette, shade, type Look } from "./look";
  import { EYE_SPOTS, HEADS, f2, heart, spiral, star } from "./lookArt";

  interface Props {
    look: Look;
    /** Width and height in CSS pixels. A background style draws from 32 px up, so a face reads at 24. */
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
  let { look, size = 32, mood = "idle", sway = 1, label, seed = 0, bare = false }: Props = $props();

  const uid = $props.id();
  const p = $derived(palette(look));
  const head = $derived(HEADS[look.head]);
  const spots = $derived(EYE_SPOTS[look.eyes]);
  const blink = $derived(`${-((seed * 1.7) % 6).toFixed(2)}s`);
  /** A hat's own color, or the one it wears when none is picked. */
  const hat = (natural: string) => p.hat ?? natural;
  /** The color of what grows on top, or its own where none is picked. */
  const onTop = (natural: string) => p.top ?? natural;

  const scales = $derived.by(() => {
    const out: { x: number; y: number }[] = [];
    for (let row = 0; row < 6; row++) {
      for (let col = 0; col < 8; col++) {
        const x = col * 14 + (row % 2 ? 7 : 0) - 2;
        const y = 22 + row * 12;
        if (!(y > 38 && y < 82 && x > 16 && x < 84)) out.push({ x, y });
      }
    }
    return out;
  });
  const beads = Array.from({ length: 9 }, (_, i) => {
    const t = (i / 8) * Math.PI;
    return { x: f2(50 - Math.cos(t) * 30), y: f2(86 + Math.sin(t) * 7), odd: i % 2 === 1 };
  });
  const rays = Array.from({ length: 12 }, (_, i) => {
    const t1 = (i / 12) * Math.PI * 2;
    const t2 = t1 + Math.PI / 18;
    return `M50 50 L${f2(50 + Math.cos(t1) * 80)} ${f2(50 + Math.sin(t1) * 80)} L${f2(50 + Math.cos(t2) * 80)} ${f2(50 + Math.sin(t2) * 80)} Z`;
  });
  const SKY_STARS = [[14, 22, 3.5], [84, 18, 3], [10, 72, 2.6], [88, 78, 3.6], [72, 8, 2.2], [26, 92, 2.2], [50, 4, 2]];
  const SKY_BUBBLES = [[14, 30, 6], [86, 26, 5], [12, 74, 4.5], [88, 70, 7], [70, 92, 4], [30, 8, 3.5]];

  // Glasses are built from the eyes they sit over.
  const ring = (e: { x: number; y: number; r: number }, pad: number) =>
    `M${f2(e.x - e.r - pad)} ${e.y} A${e.r + pad} ${e.r + pad} 0 1 0 ${f2(e.x + e.r + pad)} ${e.y} A${e.r + pad} ${e.r + pad} 0 1 0 ${f2(e.x - e.r - pad)} ${e.y} Z`;
  const bridges = (pad: number) =>
    spots
      .slice(1)
      .map((e, i) => {
        const q = spots[i];
        return `M${f2(q.x + q.r + pad)} ${q.y} Q${f2((q.x + e.x) / 2)} ${f2(Math.min(q.y, e.y) - 4)} ${f2(e.x - e.r - pad)} ${e.y}`;
      })
      .join(" ");
  const arms = (pad: number) => {
    const l = spots[0];
    const r = spots[spots.length - 1];
    return `M${f2(l.x - l.r - pad)} ${l.y} L12 ${l.y - 4} M${f2(r.x + r.r + pad)} ${r.y} L88 ${r.y - 4}`;
  };
  const shadeRing = (e: { x: number; y: number; r: number }) =>
    `M${f2(e.x - e.r - 3.5)} ${e.y + 1} A${f2(e.r + 3.5)} ${f2(e.r + 1.5)} 0 1 0 ${f2(e.x + e.r + 3.5)} ${e.y + 1} A${f2(e.r + 3.5)} ${f2(e.r + 1.5)} 0 1 0 ${f2(e.x - e.r - 3.5)} ${e.y + 1} Z`;
  const cinemaFrame = (e: { x: number; y: number; r: number }) =>
    `M${f2(e.x - e.r - 3)} ${f2(e.y - e.r - 1)} h${f2(e.r * 2 + 6)} v${f2(e.r * 2 + 2)} h${f2(-(e.r * 2 + 6))} Z`;
  const glassesY = $derived(spots.reduce((s, e) => s + e.y, 0) / spots.length);
  const visor = $derived.by(() => {
    const l = spots[0];
    const r = spots[spots.length - 1];
    const t = Math.min(...spots.map((e) => e.y - e.r)) - 4;
    const b = Math.max(...spots.map((e) => e.y + e.r)) + 3;
    return { x: f2(l.x - l.r - 6), y: f2(t), w: f2(r.x + r.r - l.x + l.r + 12), h: f2(b - t), glint: f2(l.x - l.r), glintTo: f2(l.x + 4), glintY: f2(t + 4) };
  });
  const monocle = $derived(spots[spots.length - 1]);
  /** How far a hat sits from where a round head's crown is. */
  const hatDy = $derived(f2(head.crown - 24));
</script>

{#snippet stalk(d: string, col: string)}
  <path {d} fill="none" stroke-width="6" />
  <path {d} fill="none" stroke={col} stroke-width="2.5" />
{/snippet}

{#snippet frame(d: string, gc: string, w: number)}
  <path {d} fill="none" stroke={INK} stroke-width={w + 2.4} stroke-linejoin="round" />
  <path {d} fill="none" stroke={gc} stroke-width={w} stroke-linejoin="round" />
{/snippet}

{#snippet eye(e: { x: number; y: number; r: number })}
  {@const x = e.x}
  {@const y = e.y}
  {@const r = e.r}
  {#if look.look === "dot"}
    <circle cx={x} cy={y} r={f2(r * 0.6)} fill={INK} />
    <circle cx={f2(x + r * 0.2)} cy={f2(y - r * 0.2)} r={f2(r * 0.18)} fill="#fff" />
  {:else if look.look === "cat"}
    <circle cx={x} cy={y} {r} fill={p.eye ?? "#fcd34d"} stroke={INK} stroke-width="2" />
    <ellipse cx={x} cy={y} rx={f2(r * 0.22)} ry={f2(r * 0.78)} fill={INK} />
  {:else if look.look === "happy"}
    <path d="M{f2(x - r * 0.75)} {f2(y + r * 0.25)} Q{x} {f2(y - r * 0.85)} {f2(x + r * 0.75)} {f2(y + r * 0.25)}" fill="none" stroke={INK} stroke-width={f2(Math.max(2.2, r * 0.3))} stroke-linecap="round" />
  {:else if look.look === "robot"}
    <rect x={f2(x - r)} y={f2(y - r * 0.8)} width={f2(r * 2)} height={f2(r * 1.6)} rx={f2(r * 0.3)} fill={INK} stroke={INK} stroke-width="2" />
    <rect x={f2(x - r * 0.62)} y={f2(y - r * 0.32)} width={f2(r * 1.24)} height={f2(r * 0.64)} rx={f2(r * 0.2)} fill={p.eye ?? "#22d3ee"} />
  {:else}
    <circle cx={x} cy={y} {r} fill="#fff" stroke={INK} stroke-width="2" />
    {#if look.look === "googly" || look.look === "lashes"}
      {#if p.eye}<circle cx={f2(x + r * 0.2)} cy={f2(y + r * 0.15)} r={f2(r * 0.66)} fill={p.eye} />{/if}
      {#if look.look === "googly"}
        <circle cx={f2(x + r * 0.25)} cy={f2(y + r * 0.2)} r={f2(r * 0.5)} fill={INK} />
        <circle cx={f2(x + r * 0.38)} cy={f2(y + r * 0.05)} r={f2(r * 0.14)} fill="#fff" />
      {:else}
        <circle cx={f2(x + r * 0.2)} cy={f2(y + r * 0.2)} r={f2(r * 0.5)} fill={INK} />
        <circle cx={f2(x + r * 0.34)} cy={f2(y + r * 0.05)} r={f2(r * 0.14)} fill="#fff" />
        <path d="M{f2(x - r * 0.7)} {f2(y - r * 0.7)} L{f2(x - r * 1.1)} {f2(y - r * 1.15)} M{x} {f2(y - r)} L{x} {f2(y - r * 1.5)} M{f2(x + r * 0.7)} {f2(y - r * 0.7)} L{f2(x + r * 1.1)} {f2(y - r * 1.15)}" stroke={INK} stroke-width={f2(Math.max(1.6, r * 0.2))} stroke-linecap="round" />
      {/if}
    {:else if look.look === "sleepy"}
      <circle cx={x} cy={f2(y + r * 0.3)} r={f2(r * (p.eye ? 0.55 : 0.45))} fill={p.eye ?? INK} />
      {#if p.eye}<circle cx={x} cy={f2(y + r * 0.3)} r={f2(r * 0.3)} fill={INK} />{/if}
      <path d="M{f2(x - r)} {y} A{r} {r} 0 0 1 {f2(x + r)} {y} Z" fill={p.skin} stroke={INK} stroke-width="2" stroke-linejoin="round" />
    {:else if look.look === "starry"}
      <polygon points={star(x, y, r * 0.78)} fill={p.eye ?? "#facc15"} stroke={INK} stroke-width="1.2" stroke-linejoin="round" />
    {:else if look.look === "spiral"}
      <path d={spiral(x, y, r * 0.8)} fill="none" stroke={INK} stroke-width="1.6" stroke-linecap="round" />
    {:else if look.look === "heart"}
      <path d={heart(x, y + r * 0.05, r * 1.35)} fill={p.eye ?? "#fb7185"} stroke={INK} stroke-width="1.2" stroke-linejoin="round" />
    {:else if look.look === "sparkle"}
      <circle cx={x} cy={f2(y + r * 0.1)} r={f2(r * 0.72)} fill={p.eye ?? "#60a5fa"} />
      <circle cx={x} cy={f2(y + r * 0.1)} r={f2(r * 0.45)} fill={INK} />
      <circle cx={f2(x + r * 0.28)} cy={f2(y - r * 0.2)} r={f2(r * 0.22)} fill="#fff" />
      <circle cx={f2(x - r * 0.25)} cy={f2(y + r * 0.35)} r={f2(r * 0.11)} fill="#fff" />
    {:else if look.look === "cross"}
      <path d="M{f2(x - r * 0.45)} {f2(y - r * 0.45)} L{f2(x + r * 0.45)} {f2(y + r * 0.45)} M{f2(x + r * 0.45)} {f2(y - r * 0.45)} L{f2(x - r * 0.45)} {f2(y + r * 0.45)}" stroke={INK} stroke-width={f2(Math.max(1.8, r * 0.24))} stroke-linecap="round" />
    {/if}
  {/if}
{/snippet}

<svg
  class="alien mood-{mood}"
  viewBox="0 0 100 100"
  width={size}
  height={size}
  role={label ? "img" : undefined}
  aria-label={label ? `${label}: ${describe(look)}` : undefined}
  aria-hidden={label ? undefined : "true"}
  focusable="false"
  data-mood={mood}
  style:--blink={blink}
  style:--sway={sway}
>
  <defs>
    <clipPath id="{uid}-disc"><circle cx="50" cy="50" r="50" /></clipPath>
    <clipPath id="{uid}-head"><path d={head.d} /></clipPath>
  </defs>
  <g clip-path={bare ? undefined : `url(#${uid}-disc)`}>
    {#if !bare}
      <circle cx="50" cy="50" r="50" fill={p.backdrop} />
      {#if size >= 32}
        {#if look.sky === "stars"}
          <g fill={p.sky}>
            {#each SKY_STARS as [x, y, r], i (i)}<polygon points={star(x, y, r, 0.35, 4)} />{/each}
          </g>
        {:else if look.sky === "rays"}
          <g fill={p.sky}>{#each rays as d, i (i)}<path {d} />{/each}</g>
        {:else if look.sky === "rings"}
          <g fill="none" stroke={p.sky} stroke-width="4"><circle cx="50" cy="50" r="38" /><circle cx="50" cy="50" r="46" /></g>
        {:else if look.sky === "bubbles"}
          <g fill={p.sky}>
            {#each SKY_BUBBLES as [cx, cy, r], i (i)}<circle {cx} {cy} {r} />{/each}
          </g>
        {/if}
      {/if}
    {/if}
    <g class="body">
      <!-- What grows on top sits behind the head, so the head hides its roots. -->
      <g class="top">
        <g transform="translate(0 {head.lift})" fill={p.skin} stroke={INK} stroke-width="2.5" stroke-linejoin="round" stroke-linecap="round">
          {#if look.top === "antennae"}
            <!-- Each stalk is skin over ink, so it shows on a dark background as on a light one. -->
            {@render stalk("M40 42 L30 11 M60 42 L70 11", p.skin)}
            <circle cx="30" cy="11" r="5.5" fill={onTop(p.skin)} /><circle cx="70" cy="11" r="5.5" fill={onTop(p.skin)} />
          {:else if look.top === "antenna"}
            {@render stalk("M50 42 L50 9", p.skin)}
            <circle cx="50" cy="9" r="6" fill={onTop(p.skin)} />
          {:else if look.top === "pointyEars"}
            <path d="M32 58 L3 24 L42 38 Z M68 58 L97 24 L58 38 Z" fill={onTop(p.skin)} />
          {:else if look.top === "roundEars"}
            <circle cx="14" cy="46" r="12" fill={onTop(p.skin)} /><circle cx="86" cy="46" r="12" fill={onTop(p.skin)} />
            <circle cx="13" cy="46" r="5.5" fill={INK} fill-opacity="0.2" stroke="none" />
            <circle cx="87" cy="46" r="5.5" fill={INK} fill-opacity="0.2" stroke="none" />
          {:else if look.top === "fins"}
            <path d="M34 44 Q35 14 50 2 Q65 14 66 44 Z" fill={onTop(p.skin)} />
            <path d="M43 34 Q46 18 50 9 M57 34 Q54 18 50 9" fill="none" stroke-width="1.5" />
          {:else if look.top === "horns"}
            <path d="M36 42 C30 30 20 24 12 22 C20 18 34 22 42 34 Z M64 42 C70 30 80 24 88 22 C80 18 66 22 58 34 Z" fill={onTop("#fff7ed")} />
            <path d="M27 28 L31 32 M73 28 L69 32" stroke-width="1.5" />
          {:else if look.top === "springs"}
            {@render stalk("M40 42 C30 38 44 32 34 28 C24 24 40 18 30 14 C24 11 28 8 28 8 M60 42 C70 38 56 32 66 28 C76 24 60 18 70 14 C76 11 72 8 72 8", p.skin)}
            <circle cx="28" cy="8" r="5" fill={onTop(p.skin)} /><circle cx="72" cy="8" r="5" fill={onTop(p.skin)} />
          {:else if look.top === "sprout"}
            {@render stalk("M50 42 L50 16", "#86efac")}
            <path d="M50 20 C42 8 30 10 26 14 C33 21 43 22 50 20 Z M50 16 C56 4 68 4 74 8 C67 15 57 17 50 16 Z" fill={onTop("#86efac")} />
            <path d="M48 18 L33 14 M52 14 L66 8" fill="none" stroke-width="1.2" />
          {:else if look.top === "stalks"}
            {@render stalk("M42 42 L30 14 M58 42 L70 14", p.skin)}
            <circle cx="30" cy="12" r="8" fill="#fff" /><circle cx="70" cy="12" r="8" fill="#fff" />
            <circle cx="31.5" cy="13" r="3.8" fill={p.top ?? INK} stroke="none" /><circle cx="71.5" cy="13" r="3.8" fill={p.top ?? INK} stroke="none" />
          {:else if look.top === "tuft"}
            <path d="M50 34 C44 22 36 16 26 16 C34 22 40 30 44 38 Z M50 34 C50 20 54 10 62 4 C60 14 58 26 56 36 Z M50 34 C58 24 68 20 78 22 C70 26 62 32 56 38 Z" fill={onTop(p.skin)} />
          {:else if look.top === "spikes"}
            <path d="M24 46 L22 24 L34 36 L38 14 L46 32 L50 8 L54 32 L62 14 L66 36 L78 24 L76 46 Z" fill={onTop(p.skin)} />
          {:else if look.top === "bunny"}
            <path d="M38 40 C28 22 28 2 37 2 C46 2 47 22 45 40 Z M62 40 C72 22 72 2 63 2 C54 2 53 22 55 40 Z" fill={onTop(p.skin)} />
            <path d="M39 34 C34 22 34 9 37 8 C41 9 42 22 42 34 Z M61 34 C66 22 66 9 63 8 C59 9 58 22 58 34 Z" fill="#fda4af" stroke="none" />
          {:else if look.top === "tentacles"}
            {@render stalk("M38 42 C26 36 34 26 24 20 C16 15 12 20 14 24 M62 42 C74 36 66 26 76 20 C84 15 88 20 86 24 M50 40 C46 28 56 20 50 8", p.skin)}
            <circle cx="14" cy="24" r="3.6" fill={onTop(p.skin)} /><circle cx="86" cy="24" r="3.6" fill={onTop(p.skin)} />
            <circle cx="50" cy="8" r="3.6" fill={onTop(p.skin)} />
          {/if}
        </g>
      </g>
      <path class="head" d={head.d} fill={p.skin} stroke={INK} stroke-width="3" stroke-linejoin="round" />
      <g clip-path="url(#{uid}-head)">
        {#if look.pattern === "stripes"}
          <g fill={p.pattern}>
            <rect x="0" y="27" width="100" height="6" /><rect x="0" y="40" width="100" height="5" />
            <rect x="0" y="62" width="100" height="5" /><rect x="0" y="76" width="100" height="6" />
          </g>
        {:else if look.pattern === "tiger"}
          <path fill={p.pattern} d="M10 30 L34 36 L12 42 Z M8 58 L30 62 L10 68 Z M14 80 L34 78 L22 90 Z M90 30 L66 36 L88 42 Z M92 58 L70 62 L90 68 Z M86 80 L66 78 L78 90 Z M44 10 L50 30 L56 10 Z" />
        {:else if look.pattern === "belly"}
          <ellipse cx="50" cy="94" rx="30" ry="20" fill={p.pattern} />
        {:else if look.pattern === "cap"}
          <path d="M0 0 H100 V38 Q50 30 0 38 Z" fill={p.pattern} />
        {:else if look.pattern === "polka"}
          <g fill={p.pattern}>
            <circle cx="24" cy="34" r="5" /><circle cx="76" cy="30" r="4.5" /><circle cx="18" cy="66" r="5" /><circle cx="82" cy="64" r="5.5" />
            <circle cx="50" cy="28" r="3.5" /><circle cx="34" cy="86" r="4" /><circle cx="68" cy="86" r="4.5" />
          </g>
        {:else if look.pattern === "stars"}
          <g fill={p.pattern}>
            <polygon points={star(24, 34, 5)} /><polygon points={star(78, 32, 4.5)} /><polygon points={star(18, 68, 4.5)} />
            <polygon points={star(82, 70, 5)} /><polygon points={star(50, 88, 4)} />
          </g>
        {:else if look.pattern === "scales"}
          {#each scales as s, i (i)}
            <path d="M{s.x - 6} {s.y} A6 6 0 0 0 {s.x + 6} {s.y}" fill="none" stroke={p.pattern} stroke-width="2.4" />
          {/each}
        {/if}
        {#if look.extra === "spots"}
          <g fill={INK} fill-opacity="0.16">
            <circle cx="27" cy="62" r="5" /><circle cx="74" cy="66" r="4" /><circle cx="62" cy="32" r="3.5" />
            <circle cx="36" cy="34" r="2.5" /><circle cx="58" cy="84" r="3" />
          </g>
        {:else if look.extra === "freckles"}
          <g fill={INK} fill-opacity="0.55">
            <circle cx="27" cy="61" r="1.4" /><circle cx="31" cy="64" r="1.4" /><circle cx="24" cy="65" r="1.4" />
            <circle cx="73" cy="61" r="1.4" /><circle cx="69" cy="64" r="1.4" /><circle cx="76" cy="65" r="1.4" />
          </g>
        {:else if look.extra === "blush"}
          <g fill="#f43f5e" fill-opacity="0.45">
            <ellipse cx="26" cy="64" rx="6.5" ry="3.5" /><ellipse cx="74" cy="64" rx="6.5" ry="3.5" />
          </g>
        {/if}
      </g>
      {#if look.pattern !== "none"}
        <path d={head.d} fill="none" stroke={INK} stroke-width="3" stroke-linejoin="round" />
      {/if}
      {#if look.extra === "horn"}
        <path d="M43 41 Q47 24 50 10 Q53 24 57 41 Z" fill="#fff7ed" stroke={INK} stroke-width="2.5" stroke-linejoin="round" />
        <path d="M45.5 33 L54.5 31 M47 25 L53 23.5" stroke={INK} stroke-width="1.5" stroke-linecap="round" />
      {:else if look.extra === "whiskers"}
        <path d="M28 63 L12 59 M28 67 L11 68 M72 63 L88 59 M72 67 L89 68" stroke={INK} stroke-width="1.8" stroke-linecap="round" />
      {:else if look.extra === "nose"}
        <ellipse cx="50" cy="61" rx="4" ry="3" fill={INK} />
        <circle cx="48.6" cy="60" r="1.1" fill="#fff" fill-opacity="0.7" />
      {:else if look.extra === "snout"}
        <ellipse cx="50" cy="61" rx="8.5" ry="5.5" fill="#fda4af" stroke={INK} stroke-width="2" />
        <ellipse cx="46.8" cy="61" rx="1.6" ry="2.2" fill={INK} /><ellipse cx="53.2" cy="61" rx="1.6" ry="2.2" fill={INK} />
      {:else if look.extra === "gem"}
        <polygon points="50,25 55.5,31 50,37 44.5,31" fill="#67e8f9" stroke={INK} stroke-width="2" stroke-linejoin="round" />
        <path d="M48 29 L50 27" stroke="#fff" stroke-width="1.4" stroke-linecap="round" />
      {:else if look.extra === "bandage"}
        <g transform="rotate(-30 75 66)">
          <rect x="67" y="63" width="16" height="6" rx="2.5" fill="#fde68a" stroke={INK} stroke-width="1.6" />
          <circle cx="73" cy="66" r="0.8" fill={INK} /><circle cx="77" cy="66" r="0.8" fill={INK} />
        </g>
      {/if}
      <g class="eyes">
        {#each spots as e, i (i)}
          <g class="eye">{@render eye(e)}</g>
        {/each}
      </g>
      <g>
        {#if look.glasses === "round"}
          {@render frame(`${spots.map((e) => ring(e, 2.5)).join(" ")} ${bridges(2.5)} ${arms(2.5)}`, p.glasses, 2.4)}
        {:else if look.glasses === "shades"}
          {#each spots as e, i (i)}
            <ellipse cx={e.x} cy={e.y + 1} rx={f2(e.r + 3.5)} ry={f2(e.r + 1.5)} fill={INK} fill-opacity="0.92" />
            <path d="M{f2(e.x - e.r * 0.6)} {f2(e.y - e.r * 0.3)} L{f2(e.x - e.r * 0.1)} {f2(e.y - e.r * 0.75)}" stroke="#fff" stroke-opacity="0.6" stroke-width="1.6" stroke-linecap="round" />
          {/each}
          {@render frame(`${spots.map(shadeRing).join(" ")} ${bridges(3.5)} ${arms(3.5)}`, p.glasses, 2.2)}
        {:else if look.glasses === "star"}
          {#each spots as e, i (i)}
            <polygon points={star(e.x, e.y, e.r + 7, 0.55)} fill={p.glasses} fill-opacity="0.28" stroke={INK} stroke-width="4.6" stroke-linejoin="round" />
            <polygon points={star(e.x, e.y, e.r + 7, 0.55)} fill="none" stroke={p.glasses} stroke-width="2.2" stroke-linejoin="round" />
          {/each}
        {:else if look.glasses === "heart"}
          {#each spots as e, i (i)}
            <path d={heart(e.x, e.y + 1, (e.r + 5) * 2)} fill={p.glasses} fill-opacity="0.3" stroke={INK} stroke-width="4.6" stroke-linejoin="round" />
            <path d={heart(e.x, e.y + 1, (e.r + 5) * 2)} fill="none" stroke={p.glasses} stroke-width="2.2" stroke-linejoin="round" />
          {/each}
        {:else if look.glasses === "goggles"}
          <path d="M6 {f2(glassesY)} H94" stroke={INK} stroke-width="7" />
          <path d="M6 {f2(glassesY)} H94" stroke={p.glasses} stroke-width="3.5" />
          {#each spots as e, i (i)}
            <circle cx={e.x} cy={e.y} r={f2(e.r + 3.5)} fill="#bae6fd" fill-opacity="0.35" stroke={INK} stroke-width="7.5" />
            <circle cx={e.x} cy={e.y} r={f2(e.r + 3.5)} fill="none" stroke={p.glasses} stroke-width="4" />
          {/each}
        {:else if look.glasses === "monocle"}
          {@render frame(ring(monocle, 2.5), p.glasses, 2.4)}
          <path d="M{f2(monocle.x + monocle.r * 0.4)} {f2(monocle.y + monocle.r + 2.5)} Q{f2(monocle.x + 6)} {f2(monocle.y + 26)} {f2(monocle.x + 14)} 96" fill="none" stroke={p.glasses} stroke-width="1.6" stroke-dasharray="2 1.6" />
        {:else if look.glasses === "visor"}
          <rect x={visor.x} y={visor.y} width={visor.w} height={visor.h} rx={f2(visor.h / 2)} fill={p.glasses} fill-opacity="0.55" stroke={INK} stroke-width="2.6" />
          <path d="M{visor.glint} {visor.glintY} H{visor.glintTo}" stroke="#fff" stroke-opacity="0.7" stroke-width="2" stroke-linecap="round" />
        {:else if look.glasses === "cinema"}
          {#each spots as e, i (i)}
            <rect x={f2(e.x - e.r - 3)} y={f2(e.y - e.r - 1)} width={f2(e.r * 2 + 6)} height={f2(e.r * 2 + 2)} rx="2.5" fill={i % 2 ? "#22d3ee" : "#f43f5e"} fill-opacity="0.55" />
          {/each}
          {@render frame(`${spots.map(cinemaFrame).join(" ")} ${bridges(3)}`, p.glasses, 2.4)}
        {/if}
      </g>
      <g class="mouth" stroke={INK} stroke-width="3" stroke-linecap="round" stroke-linejoin="round">
        {#if look.mouth === "smile"}
          <path d="M38 69 Q50 81 62 69" fill="none" />
        {:else if look.mouth === "grin"}
          <path d="M34 67 Q50 87 66 67 Z" fill="#fff" stroke-width="2.5" />
          <path d="M43 69 L43.5 76 M50 69 L50 78.5 M57 69 L56.5 76" stroke-width="1.5" />
        {:else if look.mouth === "ooh"}
          <ellipse cx="50" cy="73" rx="5" ry="6.5" fill={INK} stroke="none" />
        {:else if look.mouth === "fangs"}
          <path d="M42 73.4 L44.5 80.5 L47 74.8 Z M58 73.4 L55.5 80.5 L53 74.8 Z" fill="#fff" stroke-width="1.5" />
          <path d="M36 70 Q50 80 64 70" fill="none" />
        {:else if look.mouth === "tongue"}
          <path d="M37 67 Q50 85 63 67 Z" fill={INK} stroke-width="2.5" />
          <path d="M44 74.5 Q50 87 56 74.5 Q50 77 44 74.5 Z" fill="#fb7185" stroke="none" />
        {:else if look.mouth === "zigzag"}
          <path d="M35 71 L41 66 L47 72 L53 66 L59 72 L65 66" fill="none" stroke-width="2.5" />
        {:else if look.mouth === "cat"}
          <path d="M37 69 Q43.5 77 50 70 Q56.5 77 63 69" fill="none" />
        {:else if look.mouth === "buck"}
          <path d="M44.5 72 V80 H55.5 V72" fill="#fff" stroke-width="2" />
          <path d="M50 73 V80" stroke-width="1.5" />
          <path d="M36 68 Q50 78 64 68" fill="none" />
        {:else if look.mouth === "smirk"}
          <path d="M39 73 Q52 77 63 66" fill="none" />
          <path d="M61 64 L65 68" stroke-width="2" />
        {:else if look.mouth === "laugh"}
          <path d="M33 66 H67 Q67 88 50 88 Q33 88 33 66 Z" fill={INK} stroke-width="2.5" />
          <path d="M35 67.5 H65 V71 Q50 73 35 71 Z" fill="#fff" stroke="none" />
          <path d="M41 84 Q50 77 59 84 Q50 89 41 84 Z" fill="#fb7185" stroke="none" />
        {:else if look.mouth === "pout"}
          <path d="M40 77 Q50 68 60 77" fill="none" />
        {:else if look.mouth === "tusks"}
          <path d="M36 69 Q50 79 64 69" fill="none" />
          <path d="M39 70.5 L35 58 L44.5 71.5 Z M61 70.5 L65 58 L55.5 71.5 Z" fill="#fff7ed" stroke-width="1.8" />
        {:else if look.mouth === "whistle"}
          <ellipse cx="54" cy="72" rx="3.6" ry="3.8" fill="none" stroke-width="2.6" />
          <path d="M63 64 q4 -1 3 -6" fill="none" stroke-width="1.6" />
          <circle cx="62.6" cy="65" r="1.7" fill={INK} stroke="none" />
        {:else if look.mouth === "beak"}
          <path d="M40 66 L60 66 L50 82 Z" fill="#fbbf24" stroke-width="2.4" />
          <path d="M42.5 70 L57.5 70" stroke-width="1.6" />
        {/if}
      </g>
      <g stroke={INK} stroke-width="2.4" stroke-linejoin="round" stroke-linecap="round">
        {#if look.neck === "scarf"}
          <path d="M20 86 Q50 96 80 86 L82 96 Q50 106 18 96 Z" fill={p.neck ?? "#f87171"} />
          <path d="M62 94 L66 110 L76 108 L72 92 Z" fill={p.neck ?? "#f87171"} />
          <path d="M30 90 L31 99 M40 92 L41 101 M60 92 L59 101" stroke-width="1.4" stroke-opacity="0.5" />
        {:else if look.neck === "bowtie"}
          <path d="M50 90 L34 82 L34 98 Z M50 90 L66 82 L66 98 Z" fill={p.neck ?? "#f43f5e"} />
          <rect x="46" y="86" width="8" height="8" rx="2" fill={p.neck ? shade(p.neck, -0.1) : "#e11d48"} />
        {:else if look.neck === "bandana"}
          <path d="M20 84 Q50 92 80 84 L50 106 Z" fill={p.neck ?? "#60a5fa"} />
          <g fill="#fff" stroke="none" fill-opacity="0.85">
            <circle cx="40" cy="90" r="1.5" /><circle cx="50" cy="95" r="1.5" /><circle cx="60" cy="90" r="1.5" /><circle cx="50" cy="88" r="1.2" />
          </g>
        {:else if look.neck === "beads"}
          {#each beads as b, i (i)}
            <circle cx={b.x} cy={b.y} r="3.6" fill={b.odd ? "#fff" : (p.neck ?? "#c084fc")} stroke-width="1.6" />
          {/each}
        {:else if look.neck === "bell"}
          <path d="M22 86 Q50 96 78 86 L78 91 Q50 101 22 91 Z" fill={p.neck ?? "#f43f5e"} />
          <circle cx="50" cy="98" r="5.5" fill="#facc15" stroke-width="1.8" />
          <path d="M46 98 H54" stroke-width="1.3" />
        {/if}
      </g>
      {#if look.hat !== "none"}
        <g transform="translate(0 {hatDy})" stroke={INK} stroke-width="2.5" stroke-linejoin="round" stroke-linecap="round">
          {#if look.hat === "beanie"}
            <path d="M26 34 C26 10 74 10 74 34 Z" fill={hat("#60a5fa")} />
            <rect x="23" y="29" width="54" height="9" rx="4" fill={shade(hat("#60a5fa"), -0.08)} />
            <circle cx="50" cy="8" r="6" fill="#fff" />
            <path d="M38 16 V28 M50 14 V28 M62 16 V28" stroke-width="1.4" stroke-opacity="0.45" />
          {:else if look.hat === "cap"}
            <path d="M27 33 C27 10 73 10 73 33 Z" fill={hat("#f87171")} />
            <path d="M68 30 C80 26 94 28 97 33 C88 37 76 37 68 35 Z" fill={shade(hat("#f87171"), -0.06)} />
            <circle cx="50" cy="12" r="2.6" fill={INK} stroke="none" />
            <path d="M50 13 V31" stroke-width="1.3" stroke-opacity="0.45" />
          {:else if look.hat === "topHat"}
            <rect x="34" y="-2" width="32" height="30" rx="2" fill={hat("#475569")} />
            <rect x="34" y="18" width="32" height="7" fill={p.hat ? shade(p.hat, -0.2) : "#f43f5e"} />
            <path d="M20 28 H80 Q82 34 76 35 H24 Q18 34 20 28 Z" fill={hat("#475569")} />
          {:else if look.hat === "party"}
            <path d="M50 -2 L66 32 H34 Z" fill={hat("#c084fc")} />
            <path d="M42 16 L56 22 M38 26 L62 30 M46 7 L53 10" stroke="#fff" stroke-width="2.4" stroke-opacity="0.85" />
            <circle cx="50" cy="-2" r="5" fill="#fde047" />
          {:else if look.hat === "crown"}
            <path d="M28 34 L26 10 L38 22 L50 4 L62 22 L74 10 L72 34 Z" fill={hat("#facc15")} />
            <circle cx="50" cy="26" r="3.2" fill="#f43f5e" stroke-width="1.6" />
            <circle cx="37" cy="28" r="2.4" fill="#22d3ee" stroke-width="1.4" />
            <circle cx="63" cy="28" r="2.4" fill="#22d3ee" stroke-width="1.4" />
          {:else if look.hat === "headphones"}
            <path d="M16 56 C14 18 86 18 84 56" fill="none" stroke-width="8" />
            <path d="M16 56 C14 18 86 18 84 56" fill="none" stroke={hat("#334155")} stroke-width="4" />
            <rect x="6" y="44" width="16" height="26" rx="7" fill={hat("#334155")} />
            <rect x="78" y="44" width="16" height="26" rx="7" fill={hat("#334155")} />
            <rect x="10" y="49" width="8" height="16" rx="4" fill="#f43f5e" stroke-width="1.4" />
            <rect x="82" y="49" width="8" height="16" rx="4" fill="#f43f5e" stroke-width="1.4" />
          {:else if look.hat === "bow"}
            <path d="M64 20 C58 6 46 8 48 18 C50 26 58 24 64 20 Z M64 20 C72 8 84 12 82 22 C80 30 70 26 64 20 Z" fill={hat("#f472b6")} />
            <circle cx="64" cy="20" r="4" fill={shade(hat("#f472b6"), -0.1)} />
          {:else if look.hat === "flower"}
            {#each [0, 72, 144, 216, 288] as deg (deg)}
              <ellipse cx="34" cy="14" rx="5.5" ry="8.5" transform="rotate({deg} 34 22)" fill={hat("#fda4af")} />
            {/each}
            <circle cx="34" cy="22" r="5" fill="#fde047" />
          {:else if look.hat === "halo"}
            <ellipse cx="50" cy="6" rx="20" ry="6" fill="none" stroke-width="7.5" />
            <ellipse cx="50" cy="6" rx="20" ry="6" fill="none" stroke={hat("#fde047")} stroke-width="3.8" />
          {:else if look.hat === "propeller"}
            <path d="M27 33 C27 10 73 10 73 33 Z" fill={hat("#4ade80")} />
            <path d="M27 30 C40 26 60 26 73 30" fill="none" stroke-width="1.5" />
            <path d="M50 12 V4" stroke-width="2.5" />
            <path d="M50 4 C40 -1 30 2 28 5 C34 8 44 7 50 4 Z" fill="#f87171" stroke-width="1.8" />
            <path d="M50 4 C60 -1 70 2 72 5 C66 8 56 7 50 4 Z" fill="#60a5fa" stroke-width="1.8" />
            <circle cx="50" cy="4" r="2.2" fill="#fde047" stroke-width="1.2" />
          {:else if look.hat === "wizard"}
            <path d="M30 30 C38 18 42 6 58 -6 C56 6 62 20 70 30 Z" fill={hat("#6366f1")} />
            <path d="M18 31 Q50 22 82 31 Q84 37 76 37 H24 Q16 37 18 31 Z" fill={hat("#6366f1")} />
            <polygon points={star(48, 20, 4.5)} fill="#fde047" stroke-width="1.2" />
          {/if}
        </g>
      {/if}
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
