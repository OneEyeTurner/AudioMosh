<script lang="ts">
  // The alien maker in Settings: a live preview, a stepper for each shape and a row of swatches
  // for each colour. Every change saves at once through the settings, which also tells the room.
  import { store } from "./store.svelte";
  import Avatar from "./Avatar.svelte";
  import { fromOld } from "./look";
  import {
    BACKDROP_RGB, FEATURE_LABEL, LABELS, OPTIONS, SKIN_RGB,
    describe, inkOn, position, reroll, safe, step, type Avatar as Alien, type Feature, type Mood,
  } from "./avatar";

  const SHAPES = ["head", "eyes", "look", "mouth", "top", "extra"] as const satisfies readonly Feature[];
  /** What each stepper's buttons say they change, read as "Next head" or "Previous thing on top". */
  const STEPS: Record<(typeof SHAPES)[number], string> = {
    head: "head", eyes: "number of eyes", look: "eye style", mouth: "mouth", top: "thing on top", extra: "face extra",
  };
  const COLOURS = [
    { key: "skin", rgb: SKIN_RGB },
    { key: "backdrop", rgb: BACKDROP_RGB },
  ] as const;

  const alien = $derived(safe(store.settings.avatar));
  let dancing = $state(false);
  let cheering = $state(false);
  let cheerTimer: ReturnType<typeof setTimeout> | undefined;
  const mood: Mood = $derived(dancing ? "dance" : cheering ? "cheer" : "idle");

  /** What changed, said once by screen readers. Each stepper's own value stays quiet, so
   * Randomize does not read out six of them. */
  let said = $state("");

  /** Saves `next`, then says `what` once it saved. A failed save puts the old alien back and
   * shows a toast, so nothing is said for it. */
  async function save(next: Alien, what?: string) {
    if ((await store.saveSettings({ avatar: next })) === null && what) said = what;
  }
  const name = (a: Alien, f: Feature) => (LABELS[f] as Record<string, string>)[a[f]];

  function stepBy(f: Feature, dir: 1 | -1) {
    const next = step(alien, f, dir);
    void save(next, `${FEATURE_LABEL[f]}: ${name(next, f)}, ${position(next, f)}`);
  }

  function randomize() {
    const next = reroll(alien, Math.random);
    void save(next, `New alien: ${describe(next)}`);
    cheering = true;
    clearTimeout(cheerTimer);
    cheerTimer = setTimeout(() => (cheering = false), 1400);
  }

  $effect(() => () => clearTimeout(cheerTimer));
</script>

<div class="maker" data-testid="avatar-maker">
  <div class="stage">
    <div class="preview" data-testid="avatar-preview">
      <Avatar look={fromOld(alien)} size={112} {mood} label="Your alien" />
    </div>
    <div class="actions">
      <button type="button" class="btn" data-testid="avatar-randomize" onclick={randomize}>Randomize</button>
      <!-- Hidden when motion is reduced, where the alien holds still. -->
      <button type="button" class="btn dance" data-testid="avatar-dance" aria-pressed={dancing} onclick={() => (dancing = !dancing)}>Dance</button>
    </div>
  </div>

  <div class="shapes">
    {#each SHAPES as f (f)}
      <div class="shape" role="group" aria-labelledby={`avatar-${f}-label`} data-testid={`avatar-${f}`}>
        <span class="setting-label" id={`avatar-${f}-label`}>{FEATURE_LABEL[f]}</span>
        <div class="stepper">
          <button type="button" class="icon-btn" data-testid={`avatar-${f}-prev`} aria-label={`Previous ${STEPS[f]}`} aria-describedby={`avatar-${f}-value`} onclick={() => stepBy(f, -1)}>‹</button>
          <span class="value" id={`avatar-${f}-value`} data-testid={`avatar-${f}-value`} data-value={alien[f]}>
            {name(alien, f)}<span class="sr-only">, {position(alien, f)}</span>
          </span>
          <button type="button" class="icon-btn" data-testid={`avatar-${f}-next`} aria-label={`Next ${STEPS[f]}`} aria-describedby={`avatar-${f}-value`} onclick={() => stepBy(f, 1)}>›</button>
        </div>
      </div>
    {/each}
  </div>

  {#each COLOURS as c (c.key)}
    <fieldset class="colours" data-testid={`avatar-${c.key}`}>
      <legend class="setting-label">{FEATURE_LABEL[c.key]}</legend>
      <div class="swatches">
        {#each OPTIONS[c.key] as o (o)}
          {@const rgb = (c.rgb as Record<string, string>)[o]}
          {@const label = (LABELS[c.key] as Record<string, string>)[o]}
          <label class="swatch" title={label} style:--swatch={rgb} style:--mark={inkOn(rgb)}>
            <input
              type="radio"
              name={`avatar-${c.key}`}
              value={o}
              aria-label={label}
              data-testid={`avatar-${c.key}-${o}`}
              checked={alien[c.key] === o}
              onchange={() => void save({ ...alien, [c.key]: o })}
            />
            <span aria-hidden="true"></span>
          </label>
        {/each}
      </div>
    </fieldset>
  {/each}

  <p class="help">Everyone in your rooms sees your alien beside your name. Only its choices travel, never a picture.</p>
  <p class="sr-only" aria-live="polite" data-testid="avatar-said">{said}</p>
</div>

<style>
  .maker { display: flex; flex-direction: column; gap: 14px; font-size: 13px; }
  .stage { display: flex; align-items: center; gap: 16px; }
  .preview {
    display: grid; place-items: center; width: 132px; height: 132px; flex: none;
    border-radius: 50%; background: var(--surface-2); box-shadow: inset 0 0 0 1px var(--border);
  }
  .actions { display: flex; flex-direction: column; gap: 8px; }
  :global(:root[data-motion="reduce"]) .dance { display: none; }
  .shapes { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px 16px; }
  .shape { display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  .stepper {
    display: flex; align-items: center; gap: 2px; padding: 2px;
    background: var(--bg); border: 1px solid var(--border); border-radius: var(--radius-sm);
  }
  .stepper .icon-btn { font-size: 18px; line-height: 1; flex: none; }
  .value { flex: 1; min-width: 0; text-align: center; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  fieldset { margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 6px; }
  .swatches { display: flex; flex-wrap: wrap; gap: 6px; }
  .swatch { position: relative; display: grid; width: 28px; height: 28px; cursor: pointer; }
  .swatch input { position: absolute; inset: 0; margin: 0; opacity: 0; cursor: pointer; }
  .swatch span {
    border-radius: 50%; background: var(--swatch);
    box-shadow: 0 0 0 1px var(--border), inset 0 0 0 1px rgba(0, 0, 0, 0.15);
  }
  .swatch input:checked + span { box-shadow: 0 0 0 2px var(--surface), 0 0 0 4px var(--accent-strong); }
  /* A check mark in whichever of ink or white reads on the colour. */
  .swatch input:checked + span::after {
    content: ""; display: block; width: 6px; height: 11px; margin: 6px auto 0;
    border: solid var(--mark); border-width: 0 2.5px 2.5px 0; transform: rotate(45deg);
  }
  .swatch input:focus-visible + span { outline: 2px solid var(--focus); outline-offset: 4px; }
</style>
