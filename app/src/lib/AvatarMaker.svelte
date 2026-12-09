<script lang="ts">
  // The alien maker in Settings: a live preview, three saved looks, then one tab for each part of
  // the alien. A part has tiles for its shapes (each tile is your alien wearing that option), a lock
  // that keeps it when you Randomize, and, for a part with a color, a hue and a tone slider with the
  // part's classics and the greys beside them. Every change saves at once through the settings,
  // which also tells the room, and is said once to screen readers.
  import { tick } from "svelte";
  import { store } from "./store.svelte";
  import Avatar from "./Avatar.svelte";
  import SavedLooks from "./SavedLooks.svelte";
  import type { Mood } from "./avatar";
  import {
    CLASSIC, GREY_FIRST, HUES, HUE_COUNT, PARTS, SHAPES, TONE_COUNT,
    classics, color, decode, describe, encode, fromOld, hueByte, inkOn, ladderOf, nearestOld, nearestTone, randomize, tileLook, tone, toneWord,
    type ColorSlot, type Look, type PartKey, type ShapeSlot,
  } from "./look";

  const uid = $props.id();
  const look = $derived(decode(store.settings.look, store.settings.avatar));

  let partKey = $state<PartKey>("head");
  const part = $derived(PARTS.find((p) => p.key === partKey) ?? PARTS[0]);
  /** The parts Randomize leaves alone. */
  let locked = $state<PartKey[]>([]);
  let dancing = $state(false);
  let cheering = $state(false);
  let cheerTimer: ReturnType<typeof setTimeout> | undefined;
  const mood: Mood = $derived(dancing ? "dance" : cheering ? "cheer" : "idle");
  let tabs: HTMLButtonElement[] = [];

  /** What changed, said once by screen readers. A tile or a swatch keeps quiet itself, so
   * Randomize does not read out every part. */
  let said = $state("");

  /** Saves `next` as both the 0.4.0 alien and the look, then says `what` once it saved. A failed
   * save puts the old look back and shows a toast, so nothing is said for it. */
  async function save(next: Look, what?: string) {
    if ((await store.saveSettings({ avatar: nearestOld(next), look: encode(next) })) === null && what) said = what;
  }

  function cheer() {
    cheering = true;
    clearTimeout(cheerTimer);
    cheerTimer = setTimeout(() => (cheering = false), 1400);
  }
  $effect(() => () => clearTimeout(cheerTimer));

  function shuffle() {
    if (locked.length === PARTS.length) {
      said = "Every part is kept. Unlock one to change it.";
      return;
    }
    const next = randomize(look, new Set(locked), Math.random);
    void save(next, `New alien: ${describe(next)}`);
    cheer();
  }

  function toggleLock() {
    const kept = locked.includes(part.key);
    locked = kept ? locked.filter((k) => k !== part.key) : [...locked, part.key];
    said = `${part.label} ${kept ? "no longer kept" : "kept"} on Randomize`;
  }

  /** Arrow keys, Home and End move between the parts, as they do between any tabs. */
  async function onTabKeys(e: KeyboardEvent, i: number) {
    const last = PARTS.length - 1;
    const to = e.key === "Home" ? 0 : e.key === "End" ? last : e.key === "ArrowRight" ? (i + 1) % (last + 1) : e.key === "ArrowLeft" ? (i + last) % (last + 1) : -1;
    if (to < 0) return;
    e.preventDefault();
    partKey = PARTS[to].key;
    await tick();
    tabs[to]?.focus();
  }

  /** Where the sliders rest for `role`: the color's own hue and tone, else the nearest to it, so a
   * classic or a grey shows where it sits among the hues. */
  function restAt(role: ColorSlot): [number, number] {
    const c = color(role, look[role]);
    if (c.kind === "hue") return [c.hue, c.tone];
    return c.hex ? nearestTone(role, c.hex) : [12, 2];
  }

  function slide(role: ColorSlot, which: "hue" | "tone", value: number) {
    const [h, t] = restAt(role);
    const next: [number, number] = which === "hue" ? [value, t] : [h, value];
    const byte = hueByte(next[0], next[1]);
    void save({ ...look, [role]: byte }, color(role, byte).name);
  }

  const chip = (hex: string | null) => hex ?? "repeating-linear-gradient(45deg, var(--surface-2) 0 4px, var(--bg) 4px 8px)";
  const trackOf = (cells: string[]) => `linear-gradient(90deg, ${cells.join(",")})`;
  const tabId = (key: string) => `${uid}-tab-${key}`;
  const legend = (slot: ShapeSlot) => part.groupLabels?.[slot] ?? (part.shapes.length > 1 ? slot : "Shape");
</script>

<div class="maker" data-testid="avatar-maker">
  <div class="top">
    <div>
      <div class="preview" data-testid="avatar-preview" data-look={encode(look).join(",")}>
        <Avatar {look} size={112} {mood} label="Your alien" />
      </div>
      <div class="sizes" aria-hidden="true">
        <figure><Avatar {look} size={24} /><figcaption>24 px</figcaption></figure>
        <figure><Avatar {look} size={40} /><figcaption>40 px</figcaption></figure>
      </div>
    </div>
    <div class="side">
      <div class="actions">
        <button type="button" class="btn btn-primary" data-testid="avatar-randomize" onclick={shuffle}>Randomize</button>
        <!-- Hidden when motion is reduced, where the alien holds still. -->
        <button type="button" class="btn dance" data-testid="avatar-dance" aria-pressed={dancing} onclick={() => (dancing = !dancing)}>Dance</button>
        {#if locked.length}
          <button type="button" class="btn btn-sm" data-testid="look-unlock" onclick={() => { locked = []; said = "Every part changes on Randomize again"; }}>Unlock all ({locked.length})</button>
        {/if}
      </div>
      <div class="old">
        <Avatar look={fromOld(nearestOld(look))} size={28} />
        <span>A friend still on 0.4.0 sees this alien: the nearest one 0.4.0 can draw.</span>
      </div>
    </div>
  </div>

  <div class="saved">
    <div class="group-label">Saved looks <span class="light">· up to 3, kept on this computer</span></div>
    <SavedLooks say={(text) => (said = text)} onwear={cheer} />
  </div>

  <div class="parts" role="tablist" aria-label="Parts">
    {#each PARTS as p, i (p.key)}
      {@const on = p.key === partKey}
      {@const kept = locked.includes(p.key)}
      <button
        type="button" role="tab" bind:this={tabs[i]} id={tabId(p.key)} data-testid="look-part-{p.key}"
        aria-selected={on} aria-controls="{uid}-panel" tabindex={on ? 0 : -1}
        onclick={() => (partKey = p.key)} onkeydown={(e) => onTabKeys(e, i)}
      >
        {p.label}
        {#if kept}
          <svg class="lock-icon" viewBox="0 0 24 24" width="12" height="12" aria-hidden="true" focusable="false"><path d="M6 11h12v9H6z M8 11V8a4 4 0 0 1 8 0v3" /></svg>
          <span class="sr-only">, kept on Randomize</span>
        {/if}
      </button>
    {/each}
  </div>

  <div class="panel" role="tabpanel" id="{uid}-panel" aria-labelledby={tabId(part.key)}>
    <div class="panel-head">
      <h4>{part.label}</h4>
      <button
        type="button" class="lock" data-testid="look-lock" aria-pressed={locked.includes(part.key)}
        aria-label="Keep {part.noun} when randomizing" onclick={toggleLock}
      >
        <svg viewBox="0 0 24 24" width="13" height="13" aria-hidden="true" focusable="false"><path d={locked.includes(part.key) ? "M6 11h12v9H6z M8 11V8a4 4 0 0 1 8 0v3" : "M6 11h12v9H6z M8 11V8a4 4 0 0 1 7.5-2"} /></svg>
        {locked.includes(part.key) ? "Kept on Randomize" : "Keep on Randomize"}
      </button>
    </div>

    {#each part.shapes as slot (slot)}
      {@const list = SHAPES[slot]}
      <fieldset class="tiles" role="radiogroup" aria-labelledby="{uid}-{slot}-legend">
        <legend class="group-label" id="{uid}-{slot}-legend">{legend(slot)} <span class="light">· {list.length}</span></legend>
        {#each list as op, i (op.id)}
          <label class="tile" title={op.label}>
            <input
              type="radio" name="{uid}-{slot}" value={op.id} data-testid="look-tile-{slot}-{op.id}"
              aria-label="{op.label}, {i + 1} of {list.length}" checked={look[slot] === op.id}
              onchange={() => save({ ...look, [slot]: op.id }, op.label)}
            />
            <span class="pic"><Avatar look={tileLook(look, slot, op.id)} size={52} seed={99} /></span>
            <span class="cap">{op.label}</span>
          </label>
        {/each}
      </fieldset>
    {/each}

    {#if part.color}
      {@const role = part.color}
      {@const c = color(role, look[role])}
      {@const [h, t] = restAt(role)}
      {@const ladder = ladderOf(role)}
      {@const rest = color(role, hueByte(h, t))}
      <div class="picker" role="group" aria-labelledby="{uid}-picker">
        <div class="now">
          <span class="chip" style:background={chip(c.hex)}></span>
          <b id="{uid}-picker">{part.colorLabel}: {c.name}</b>
        </div>
        <div class="slider">
          <label for="{uid}-hue">Hue</label>
          <input
            type="range" id="{uid}-hue" min="0" max={HUE_COUNT - 1} step="1" value={h} data-testid="look-hue"
            aria-valuetext={rest.name} style:--track={trackOf(Array.from({ length: HUE_COUNT }, (_, i) => tone(ladder, i, t)))} style:--thumb={rest.hex}
            oninput={(e) => slide(role, "hue", +e.currentTarget.value)}
          />
          <span class="word" aria-hidden="true">{HUES[h][1]}</span>
        </div>
        <div class="slider">
          <label for="{uid}-tone">Tone</label>
          <input
            type="range" id="{uid}-tone" min="0" max={TONE_COUNT - 1} step="1" value={t} data-testid="look-tone"
            aria-valuetext={rest.name} style:--track={trackOf(Array.from({ length: TONE_COUNT }, (_, i) => tone(ladder, h, i)))} style:--thumb={rest.hex}
            oninput={(e) => slide(role, "tone", +e.currentTarget.value)}
          />
          <span class="word" aria-hidden="true">{toneWord(ladder, t)}</span>
        </div>
        {#snippet swatches(legendText: string, bytes: number[])}
          <fieldset class="sw-row" role="radiogroup" aria-label={legendText}>
            <legend>{legendText}</legend>
            {#each bytes as byte (byte)}
              {@const s = color(role, byte)}
              <label class="sw" class:special={!s.hex} title={s.name} style:--swatch={s.hex ?? ""} style:--mark={s.hex ? inkOn(s.hex) : "var(--text)"}>
                <input
                  type="radio" name="{uid}-{role}-{legendText}" value={byte} data-testid="look-swatch-{byte}"
                  aria-label={s.kind === "classic" ? `${s.name}, classic` : s.name} checked={look[role] === byte}
                  onchange={() => save({ ...look, [role]: byte }, s.name)}
                />
                <span aria-hidden="true"></span>
              </label>
            {/each}
          </fieldset>
        {/snippet}
        {@render swatches("Classic", classics(role).map((_, i) => CLASSIC + i))}
        {@render swatches("Greys", Array.from({ length: TONE_COUNT }, (_, i) => GREY_FIRST + i))}
      </div>
    {/if}
  </div>

  <p class="help">Friends in your room see your alien beside your name and flying your saucer, within a few seconds of each change. Only its choices travel, never a picture: 32 bytes. A room hosted on an older AudioMosh shows the nearest alien and saucer that version can draw.</p>
  <p class="sr-only" aria-live="polite" data-testid="avatar-said">{said}</p>
</div>

<style>
  .maker { display: flex; flex-direction: column; gap: 12px; font-size: 13px; }
  .top { display: grid; grid-template-columns: 132px minmax(0, 1fr); gap: 14px; align-items: start; }
  .preview {
    display: grid; place-items: center; width: 132px; height: 132px;
    border-radius: 50%; background: var(--surface-2); box-shadow: inset 0 0 0 1px var(--border); overflow: hidden;
  }
  .sizes { display: flex; align-items: end; gap: 10px; margin-top: 8px; color: var(--muted); font-size: 11px; }
  .sizes figure { margin: 0; display: grid; justify-items: center; gap: 2px; white-space: nowrap; }
  .side { display: flex; flex-direction: column; gap: 10px; min-width: 0; }
  .actions { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; }
  :global(:root[data-motion="reduce"]) .dance { display: none; }
  .old { display: flex; align-items: center; gap: 6px; color: var(--muted); font-size: 11.5px; }

  .group-label { font-size: 12px; font-weight: 600; margin-bottom: 4px; }
  .light { font-weight: 400; color: var(--muted); }

  .parts { display: flex; flex-wrap: wrap; gap: 4px; }
  .parts button {
    display: inline-flex; align-items: center; gap: 4px; padding: 4px 10px; min-height: 28px;
    background: var(--control); color: var(--text); border: 1px solid transparent; border-radius: 999px; font-size: 12.5px;
  }
  .parts button:hover { background: var(--control-hover); }
  .parts button[aria-selected="true"] { background: var(--accent-strong); color: #fff; }
  .lock-icon, .lock svg { fill: none; stroke: currentColor; stroke-width: 2; stroke-linecap: round; stroke-linejoin: round; }

  .panel { display: flex; flex-direction: column; gap: 10px; padding: 12px; border: 1px solid var(--hairline); border-radius: var(--radius-sm); }
  .panel-head { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .panel-head h4 { margin: 0; font-size: 13px; }
  .lock {
    display: inline-flex; align-items: center; gap: 5px; padding: 3px 9px; min-height: 26px;
    background: var(--control); color: var(--text); border: 1px solid transparent; border-radius: 999px; font-size: 12px;
  }
  .lock:hover { background: var(--control-hover); }
  .lock[aria-pressed="true"] { border-color: var(--amber); }

  fieldset { margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; }
  .tiles { display: flex; flex-wrap: wrap; gap: 5px; }
  .tiles legend { float: left; width: 100%; }
  .tile { position: relative; display: grid; justify-items: center; gap: 1px; width: 60px; padding: 3px 2px 2px; border-radius: 8px; color: var(--text); cursor: pointer; }
  .tile input { position: absolute; inset: 0; z-index: 1; margin: 0; opacity: 0; cursor: pointer; }
  .tile .pic { display: grid; place-items: center; width: 52px; height: 52px; }
  .tile .cap { font-size: 10.5px; line-height: 1.15; text-align: center; max-width: 58px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tile:hover { background: var(--control); }
  .tile:has(input:checked) { background: color-mix(in srgb, var(--accent) 20%, transparent); box-shadow: inset 0 0 0 2px var(--accent); }
  .tile:has(input:checked) .cap { font-weight: 650; }
  .tile:has(input:focus-visible) { outline: 2px solid var(--focus); outline-offset: 1px; }

  .picker { display: flex; flex-direction: column; gap: 8px; padding-top: 10px; border-top: 1px solid var(--hairline); }
  .now { display: flex; align-items: center; gap: 8px; }
  .chip { width: 22px; height: 22px; border-radius: 50%; flex: none; box-shadow: 0 0 0 1px var(--border), inset 0 0 0 1px rgba(0, 0, 0, 0.15); }
  .slider { display: grid; grid-template-columns: 42px minmax(0, 1fr) 76px; gap: 8px; align-items: center; font-size: 12px; }
  .slider label { font-weight: 600; }
  .slider .word { font-size: 11.5px; color: var(--muted); }
  input[type="range"] {
    -webkit-appearance: none; appearance: none; width: 100%; height: 16px; margin: 0; border-radius: 999px;
    background: var(--track); box-shadow: inset 0 0 0 1px rgba(0, 0, 0, 0.18);
  }
  input[type="range"]::-webkit-slider-thumb {
    -webkit-appearance: none; width: 20px; height: 20px; border-radius: 50%;
    background: var(--thumb, #fff); border: 3px solid var(--surface); box-shadow: 0 0 0 1.5px var(--text);
  }
  input[type="range"]::-moz-range-thumb {
    width: 14px; height: 14px; border-radius: 50%;
    background: var(--thumb, #fff); border: 3px solid var(--surface); box-shadow: 0 0 0 1.5px var(--text);
  }

  .sw-row { display: flex; flex-wrap: wrap; gap: 5px; }
  .sw-row legend { margin-bottom: 4px; font-size: 11.5px; font-weight: 600; float: left; width: 100%; }
  .sw { position: relative; display: grid; width: 24px; height: 24px; cursor: pointer; }
  .sw input { position: absolute; inset: 0; z-index: 1; margin: 0; opacity: 0; cursor: pointer; }
  .sw span { border-radius: 50%; background: var(--swatch); box-shadow: 0 0 0 1px var(--border), inset 0 0 0 1px rgba(0, 0, 0, 0.15); }
  .sw.special span { background: repeating-linear-gradient(45deg, var(--surface-2) 0 4px, var(--bg) 4px 8px); }
  .sw input:checked + span { box-shadow: 0 0 0 2px var(--surface), 0 0 0 4px var(--accent-strong); }
  /* A check mark in whichever of ink or white reads on the color. */
  .sw input:checked + span::after {
    content: ""; display: block; width: 5px; height: 9px; margin: 5px auto 0;
    border: solid var(--mark, var(--text)); border-width: 0 2.2px 2.2px 0; transform: rotate(45deg);
  }
  .sw input:focus-visible + span { outline: 2px solid var(--focus); outline-offset: 3px; }
</style>
