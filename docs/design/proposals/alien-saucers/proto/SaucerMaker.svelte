<script lang="ts">
  // The proposed saucer half of "Your alien" in Settings, under the alien maker and built the
  // same way: a preview, a stepper per shape that says its value ("Flat disc, 2 of 4"), a radio
  // group of swatches per colour, and one polite announcement per change.
  import Saucer from "./Saucer.svelte";
  import { inkOn, type Avatar } from "../../../../../app/src/lib/avatar";
  import { DOME_RGB, LIGHT_RGB, PAINT_RGB, RAINBOW, SAUCER, SAUCER_LABEL, SAUCER_LABELS, describeSaucer, stepSaucer, type Saucer as SaucerT, type SaucerFeature } from "./saucer";

  let { avatar, saucer, onchange }: { avatar: Avatar; saucer: SaucerT; onchange: (s: SaucerT) => void } = $props();

  const SHAPES = ["hull", "trim"] as const;
  const STEPS = { hull: "saucer shape", trim: "trim" };
  const COLOURS = [
    { key: "paint", rgb: PAINT_RGB as Record<string, string> },
    { key: "lights", rgb: { ...LIGHT_RGB, rainbow: `conic-gradient(${RAINBOW.join(",")})` } as Record<string, string> },
    { key: "dome", rgb: { ...DOME_RGB, open: "transparent" } as Record<string, string> },
  ] as const;
  let said = $state("");
  const pos = (f: SaucerFeature, s: SaucerT) => `${(SAUCER[f] as readonly string[]).indexOf(s[f]) + 1} of ${SAUCER[f].length}`;
  const label = (f: SaucerFeature, s: SaucerT) => (SAUCER_LABELS[f] as Record<string, string>)[s[f]];
  function set(next: SaucerT, what: string) {
    onchange(next);
    said = what;
  }
  function randomize() {
    const r = <T,>(all: readonly T[]) => all[Math.floor(Math.random() * all.length)];
    const next = { hull: r(SAUCER.hull), paint: r(SAUCER.paint), lights: r(SAUCER.lights), dome: r(SAUCER.dome), trim: r(SAUCER.trim) } as SaucerT;
    set(next, `New saucer: ${describeSaucer(next)}`);
  }
</script>

<div class="maker" data-testid="saucer-maker">
  <div class="stage">
    <div class="preview" role="img" aria-label={`Your saucer: ${describeSaucer(saucer)}`}>
      <div class="fly"><Saucer {avatar} {saucer} seed={3} /></div>
    </div>
    <div class="actions">
      <button type="button" class="btn" onclick={randomize}>Randomize saucer</button>
    </div>
  </div>
  <div class="shapes">
    {#each SHAPES as f (f)}
      <div class="shape" role="group" aria-labelledby={`saucer-${f}-label`}>
        <span class="setting-label" id={`saucer-${f}-label`}>{SAUCER_LABEL[f]}</span>
        <div class="stepper">
          <button type="button" class="icon-btn" aria-label={`Previous ${STEPS[f]}`} aria-describedby={`saucer-${f}-value`} onclick={() => { const n = stepSaucer(saucer, f, -1); set(n, `${SAUCER_LABEL[f]}: ${label(f, n)}, ${pos(f, n)}`); }}>‹</button>
          <span class="value" id={`saucer-${f}-value`}>{label(f, saucer)}<span class="sr-only">, {pos(f, saucer)}</span></span>
          <button type="button" class="icon-btn" aria-label={`Next ${STEPS[f]}`} aria-describedby={`saucer-${f}-value`} onclick={() => { const n = stepSaucer(saucer, f, 1); set(n, `${SAUCER_LABEL[f]}: ${label(f, n)}, ${pos(f, n)}`); }}>›</button>
        </div>
      </div>
    {/each}
  </div>
  {#each COLOURS as c (c.key)}
    <fieldset class="colours">
      <legend class="setting-label">{SAUCER_LABEL[c.key]}</legend>
      <div class="swatches">
        {#each SAUCER[c.key] as o (o)}
          {@const rgb = c.rgb[o]}
          <label class="swatch" class:open={o === "open"} title={label(c.key, { ...saucer, [c.key]: o })} style:--swatch={rgb} style:--mark={rgb.startsWith("#") ? inkOn(rgb) : "#1e1433"}>
            <input type="radio" name={`saucer-${c.key}`} value={o} aria-label={(SAUCER_LABELS[c.key] as Record<string, string>)[o]} checked={saucer[c.key] === o} onchange={() => set({ ...saucer, [c.key]: o }, `${SAUCER_LABEL[c.key]}: ${(SAUCER_LABELS[c.key] as Record<string, string>)[o]}`)} />
            <span aria-hidden="true"></span>
          </label>
        {/each}
      </div>
    </fieldset>
  {/each}
  <p class="help">Everyone in your rooms sees your alien fly this saucer. Only its choices travel, never a picture.</p>
  <p class="sr-only" aria-live="polite">{said}</p>
</div>

<style>
  .maker { display: flex; flex-direction: column; gap: 14px; font-size: 13px; }
  .stage { display: flex; align-items: center; gap: 16px; }
  .preview {
    display: grid; place-items: center; width: 132px; height: 132px; flex: none; overflow: hidden;
    border-radius: 50%; background: var(--surface-2); box-shadow: inset 0 0 0 1px var(--border);
  }
  .fly { width: 120px; height: 100px; animation: hover 2.4s ease-in-out infinite alternate; }
  @keyframes hover { from { transform: translateY(-3px); } to { transform: translateY(3px); } }
  :global(:root[data-motion="reduce"]) .fly { animation: none; }
  .actions { display: flex; flex-direction: column; gap: 8px; }
  .shapes { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px 16px; }
  .shape { display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  .stepper { display: flex; align-items: center; gap: 2px; padding: 2px; background: var(--bg); border: 1px solid var(--border); border-radius: var(--radius-sm); }
  .stepper .icon-btn { font-size: 18px; line-height: 1; flex: none; }
  .value { flex: 1; min-width: 0; text-align: center; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  fieldset { margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 6px; }
  .swatches { display: flex; flex-wrap: wrap; gap: 6px; }
  .swatch { position: relative; display: grid; width: 28px; height: 28px; cursor: pointer; }
  .swatch input { position: absolute; inset: 0; margin: 0; opacity: 0; cursor: pointer; }
  .swatch span { border-radius: 50%; background: var(--swatch); box-shadow: 0 0 0 1px var(--border), inset 0 0 0 1px rgba(0, 0, 0, 0.15); }
  .swatch.open span { background: repeating-linear-gradient(45deg, var(--surface-2) 0 4px, var(--bg) 4px 8px); }
  .swatch input:checked + span { box-shadow: 0 0 0 2px var(--surface), 0 0 0 4px var(--accent-strong); }
  .swatch input:checked + span::after { content: ""; display: block; width: 6px; height: 11px; margin: 6px auto 0; border: solid var(--mark); border-width: 0 2.5px 2.5px 0; transform: rotate(45deg); }
  .swatch input:focus-visible + span { outline: 2px solid var(--focus); outline-offset: 4px; }
</style>
