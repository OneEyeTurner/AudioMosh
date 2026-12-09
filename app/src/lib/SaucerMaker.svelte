<script lang="ts">
  // The saucer maker in Settings, under the alien: a live preview and five choices, like the alien
  // maker's. Paint, lights and dome are rows of swatches; the saucer shape and the trim are rows of
  // named choices. All five are native radio groups, so the arrow keys move within one. Every
  // change saves at once through the settings, which also tells the room. A member who never
  // picked a saucer flies the one drawn from their alien, so the preview shows that until they do.
  import { store } from "./store.svelte";
  import Saucer from "./Saucer.svelte";
  import { inkOn, safe } from "./avatar";
  import {
    DOME_RGB, LABELS, LIGHT_RGB, PAINT_RGB, PART_LABEL, RAINBOW, SAUCER, describeSaucer, fromAlien, labelOf, positionOf, randomSaucer,
    type Saucer as SaucerChoices, type SaucerPart,
  } from "./saucer";

  /** Which parts show swatches, and the colour each option shows. The others show their name. */
  const SWATCHES: Partial<Record<SaucerPart, (option: string) => string>> = {
    paint: (o) => PAINT_RGB[o as SaucerChoices["paint"]],
    lights: (o) => (o === "rainbow" ? `linear-gradient(90deg, ${RAINBOW.join(", ")})` : LIGHT_RGB[o as keyof typeof LIGHT_RGB]),
    dome: (o) => (o === "open" ? "transparent" : DOME_RGB[o as keyof typeof DOME_RGB]),
  };
  /** The colour the check mark has to read on, for a swatch. */
  const MARKED_ON: Record<string, string> = { rainbow: "#fde047", open: "#11141b" };
  const ORDER = ["hull", "paint", "lights", "dome", "trim"] as const satisfies readonly SaucerPart[];

  const alien = $derived(safe(store.settings.avatar));
  const picked = $derived(store.settings.saucer !== null);
  const saucer = $derived<SaucerChoices>(store.settings.saucer ?? fromAlien(alien));

  /** What changed, said once by screen readers. */
  let said = $state("");

  /** Saves `next`, then says `what` once it saved. A failed save puts the old saucer back and
   * shows a toast, so nothing is said for it. */
  async function save(next: SaucerChoices | null, what: string) {
    if ((await store.saveSettings({ saucer: next })) === null) said = what;
  }

  function choose(part: SaucerPart, option: string) {
    const next = { ...saucer, [part]: option } as SaucerChoices;
    void save(next, `${PART_LABEL[part]}: ${labelOf(part, option as never)}, ${positionOf(next, part)}`);
  }
  const randomize = () => {
    const next = randomSaucer(Math.random);
    void save(next, `New saucer: ${describeSaucer(next)}`);
  };
  const match = () => void save(null, `Saucer matches your alien: ${describeSaucer(fromAlien(alien))}`);
</script>

<div class="maker" data-testid="saucer-maker">
  <div class="stage">
    <div class="preview" role="img" aria-label={`Your saucer: ${describeSaucer(saucer)}`} data-testid="saucer-preview">
      <div class="hold"><Saucer avatar={alien} {saucer} /></div>
    </div>
    <div class="actions">
      <button type="button" class="btn" data-testid="saucer-randomize" onclick={randomize}>Randomize saucer</button>
      {#if picked}
        <button type="button" class="btn" data-testid="saucer-match" onclick={match}>Match my alien</button>
      {/if}
    </div>
  </div>

  {#each ORDER as part (part)}
    {@const swatch = SWATCHES[part]}
    <fieldset class="part" data-testid={`saucer-${part}`}>
      <legend class="setting-label">{PART_LABEL[part]}</legend>
      <div class={swatch ? "swatches" : "nameds"}>
        {#each SAUCER[part] as o (o)}
          {@const label = labelOf(part, o as never)}
          {#if swatch}
            {@const rgb = swatch(o)}
            <label class="swatch" class:open={o === "open"} title={label} style:--swatch={rgb} style:--mark={inkOn(MARKED_ON[o] ?? rgb)}>
              <input
                type="radio"
                name={`saucer-${part}`}
                value={o}
                aria-label={label}
                data-testid={`saucer-${part}-${o}`}
                checked={saucer[part] === o}
                onchange={() => choose(part, o)}
              />
              <span aria-hidden="true"></span>
            </label>
          {:else}
            <label class="named">
              <input
                type="radio"
                name={`saucer-${part}`}
                value={o}
                data-testid={`saucer-${part}-${o}`}
                checked={saucer[part] === o}
                onchange={() => choose(part, o)}
              />
              <span>{label}</span>
            </label>
          {/if}
        {/each}
      </div>
    </fieldset>
  {/each}

  <p class="help">Your saucer flies over the room with your alien aboard. Everyone sees the same one. Only its choices travel, never a picture.</p>
  <p class="sr-only" aria-live="polite" data-testid="saucer-said">{said}</p>
</div>

<style>
  .maker { display: flex; flex-direction: column; gap: 14px; font-size: 13px; }
  .stage { display: flex; align-items: center; gap: 16px; }
  /* The saucer's 120 x 100 box, drawn a tenth larger. */
  .preview {
    position: relative; width: 132px; height: 110px; flex: none; overflow: hidden;
    border-radius: var(--radius-sm); background: var(--surface-2); box-shadow: inset 0 0 0 1px var(--border);
  }
  .hold { position: absolute; left: 6px; top: 5px; width: 120px; height: 100px; }
  .actions { display: flex; flex-direction: column; gap: 8px; }
  fieldset { margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 6px; }
  .swatches, .nameds { display: flex; flex-wrap: wrap; gap: 6px; }
  .swatch { position: relative; display: grid; width: 28px; height: 28px; cursor: pointer; }
  .swatch input, .named input { position: absolute; inset: 0; margin: 0; opacity: 0; cursor: pointer; }
  .swatch span {
    border-radius: 50%; background: var(--swatch);
    box-shadow: 0 0 0 1px var(--border), inset 0 0 0 1px rgba(0, 0, 0, 0.15);
  }
  /* The open top has no dome to colour: a dashed ring. */
  .swatch.open span { background: none; box-shadow: none; border: 1.5px dashed var(--muted); }
  .swatch input:checked + span { box-shadow: 0 0 0 2px var(--surface), 0 0 0 4px var(--accent-strong); }
  .swatch input:checked + span::after {
    content: ""; display: block; width: 6px; height: 11px; margin: 6px auto 0;
    border: solid var(--mark); border-width: 0 2.5px 2.5px 0; transform: rotate(45deg);
  }
  .swatch input:focus-visible + span { outline: 2px solid var(--focus); outline-offset: 4px; }
  .named { position: relative; display: inline-flex; cursor: pointer; }
  .named span {
    padding: 5px 11px; border-radius: var(--radius-sm); font-weight: 600;
    background: var(--bg); border: 1px solid var(--border); color: var(--text);
  }
  .named input:hover + span { background: var(--surface-2); }
  .named input:checked + span { color: #fff; background: var(--accent-strong); border-color: var(--accent-strong); }
  .named input:focus-visible + span { outline: 2px solid var(--focus); outline-offset: 2px; }
</style>
