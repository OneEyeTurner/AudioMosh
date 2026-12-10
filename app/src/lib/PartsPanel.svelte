<script lang="ts" generics="K extends string, S extends string, C extends string">
  // The parts of what you make, as the maker shows them: a tab for each part, then a panel with
  // tiles for its shapes (each tile is your own piece wearing that option), a lock that keeps the
  // part when you Randomize, and, for a part with a color, a hue and a tone slider with the part's
  // classics and the greys beside them, and the checks that color passes. It serves the alien and
  // the saucer alike: `side` says which parts, shapes and colors there are, and `pic` draws a tile.
  import { tick, type Snippet } from "svelte";
  import { ratioText, type Badge } from "./legibility";
  import {
    CLASSIC, GREY_FIRST, HUES, HUE_COUNT, TONE_COUNT,
    classics, color, hueByte, inkOn, ladderOf, nearestTone, tone, toneWord,
    type Part, type Side, type Worn,
  } from "./look";

  interface Props {
    side: Side<K, S, C>;
    look: Worn<S, C>;
    /** The open part. */
    partKey: K;
    /** The parts Randomize leaves alone. */
    locked: readonly string[];
    /** Starts the test ids of this side: "look" for the alien, "saucer" for the saucer. */
    prefix: string;
    /** Roomier tiles, for a picture that is wider than tall, such as a saucer. */
    wide?: boolean;
    /** A tile's picture: your piece of this side wearing option `id` of `slot`. */
    pic: Snippet<[slot: S, id: string]>;
    /** What `byte` passes as the color of `slot`. */
    badgesFor: (slot: C, byte: number) => Badge[];
    /** A shape or a color was picked: the new look and what to say. */
    /** `what` is said once the pick saves; none for a slider step, whose own value text speaks. */
    onpick: (next: Worn<S, C>, what?: string) => void;
    onlock: (part: Part<K, S, C>) => void;
  }
  let { side, look, partKey = $bindable(), locked, prefix, wide = false, pic, badgesFor, onpick, onlock }: Props = $props();

  const uid = $props.id();
  const part = $derived(side.parts.find((p) => p.key === partKey) ?? side.parts[0]);
  const kept = $derived(locked.includes(part.key));
  let tabs: HTMLButtonElement[] = [];

  const byteOf = (slot: C): number => look[slot] as number;
  const pick = (slot: S | C, value: string | number, what?: string) => onpick({ ...look, [slot]: value }, what);

  /** Arrow keys, Home and End move between the parts, as they do between any tabs. */
  async function onTabKeys(e: KeyboardEvent, i: number) {
    const last = side.parts.length - 1;
    const to = e.key === "Home" ? 0 : e.key === "End" ? last : e.key === "ArrowRight" ? (i + 1) % (last + 1) : e.key === "ArrowLeft" ? (i + last) % (last + 1) : -1;
    if (to < 0) return;
    e.preventDefault();
    partKey = side.parts[to].key;
    await tick();
    tabs[to]?.focus();
  }

  /** Where the sliders rest for `slot`: the color's own hue and tone, else the nearest to it, so a
   * classic or a grey shows where it sits among the hues. */
  function restAt(slot: C): [number, number] {
    const role = side.role(slot);
    const c = color(role, byteOf(slot));
    if (c.kind === "hue") return [c.hue, c.tone];
    return c.hex ? nearestTone(role, c.hex) : [12, 2];
  }

  function slide(slot: C, which: "hue" | "tone", value: number) {
    const [h, t] = restAt(slot);
    pick(slot, hueByte(which === "hue" ? value : h, which === "tone" ? value : t));
  }

  const chip = (hex: string | null) => hex ?? "repeating-linear-gradient(45deg, var(--surface-2) 0 4px, var(--bg) 4px 8px)";
  const trackOf = (cells: string[]) => `linear-gradient(90deg, ${cells.join(",")})`;
  const tabId = (key: string) => `${uid}-tab-${key}`;
  const legend = (slot: S) => part.groupLabels?.[slot] ?? (part.shapes.length > 1 ? slot : "Shape");
  /** What a screen reader calls a group of shapes. Most parts' legends all read "Shape", so it names the part. */
  function groupName(slot: S, count: number): string {
    const sub = part.groupLabels?.[slot];
    return `${sub ? `${part.label}, ${sub.toLowerCase()}` : `${part.label} shape`}, ${count} choices`;
  }
</script>

<div class="parts" role="tablist" aria-label="Parts">
  {#each side.parts as p, i (p.key)}
    {@const on = p.key === part.key}
    <button
      type="button" role="tab" bind:this={tabs[i]} id={tabId(p.key)} data-testid="{prefix}-part-{p.key}"
      aria-selected={on} aria-controls="{uid}-panel" tabindex={on ? 0 : -1}
      onclick={() => (partKey = p.key)} onkeydown={(e) => onTabKeys(e, i)}
    >
      {p.label}
      {#if locked.includes(p.key)}
        <svg class="lock-icon" viewBox="0 0 24 24" width="12" height="12" aria-hidden="true" focusable="false"><path d="M6 11h12v9H6z M8 11V8a4 4 0 0 1 8 0v3" /></svg>
        <span class="sr-only">, kept on Randomize</span>
      {/if}
    </button>
  {/each}
</div>

<div class="panel" role="tabpanel" id="{uid}-panel" aria-labelledby={tabId(part.key)}>
  <div class="panel-head">
    <h4>{part.label}</h4>
    <button type="button" class="lock" data-testid="{prefix}-lock" aria-pressed={kept} onclick={() => onlock(part)}>
      <svg viewBox="0 0 24 24" width="13" height="13" aria-hidden="true" focusable="false"><path d={kept ? "M6 11h12v9H6z M8 11V8a4 4 0 0 1 8 0v3" : "M6 11h12v9H6z M8 11V8a4 4 0 0 1 7.5-2"} /></svg>
      <!-- Its name starts with the words it shows, so a voice-control user who says them reaches it. -->
      {kept ? "Kept on Randomize" : "Keep on Randomize"}<span class="sr-only">, {part.label}</span>
    </button>
  </div>

  {#each part.shapes as slot (slot)}
    {@const list = side.shapes[slot]}
    <fieldset class="tiles" class:wide role="radiogroup" aria-label={groupName(slot, list.length)}>
      <legend class="group-label">{legend(slot)} <span class="light">· {list.length}</span></legend>
      {#each list as op, i (op.id)}
        <label class="tile" title={op.label}>
          <input
            type="radio" name="{uid}-{slot}" value={op.id} data-testid="{prefix}-tile-{slot}-{op.id}"
            aria-label="{op.label}, {i + 1} of {list.length}" checked={look[slot] === op.id}
            onchange={() => pick(slot, op.id, op.label)}
          />
          <span class="pic">{@render pic(slot, op.id)}</span>
          <span class="cap">{op.label}</span>
        </label>
      {/each}
    </fieldset>
  {/each}

  {#if part.color}
    {@const slot = part.color}
    {@const role = side.role(slot)}
    {@const byte = byteOf(slot)}
    {@const c = color(role, byte)}
    {@const [h, t] = restAt(slot)}
    {@const ladder = ladderOf(role)}
    {@const rest = color(role, hueByte(h, t))}
    {@const checks = badgesFor(slot, byte)}
    <div class="picker" role="group" aria-labelledby="{uid}-picker">
      <div class="now">
        <span class="chip" style:background={chip(c.hex)}></span>
        <b id="{uid}-picker">{part.colorLabel}: {c.name}</b>
      </div>
      {#if checks.length}
        <ul class="badges" aria-label="How this color reads">
          {#each checks as b (b.label)}
            <li class="badge" class:ok={b.ok} class:bad={!b.ok} data-testid="{prefix}-badge">
              <span class="mark" aria-hidden="true">{b.ok ? "✓" : "✗"}</span> {b.label} {ratioText(b.ratio)}<span class="sr-only">, {b.ok ? "enough" : "not enough"}, needs {b.min}:1</span>
            </li>
          {/each}
        </ul>
      {/if}
      <div class="slider">
        <label for="{uid}-hue">Hue</label>
        <input
          type="range" id="{uid}-hue" min="0" max={HUE_COUNT - 1} step="1" value={h} data-testid="{prefix}-hue"
          aria-valuetext={rest.name} style:--track={trackOf(Array.from({ length: HUE_COUNT }, (_, i) => tone(ladder, i, t)))} style:--thumb={rest.hex}
          oninput={(e) => slide(slot, "hue", +e.currentTarget.value)}
        />
        <span class="word" aria-hidden="true">{HUES[h][1]}</span>
      </div>
      <div class="slider">
        <label for="{uid}-tone">Tone</label>
        <input
          type="range" id="{uid}-tone" min="0" max={TONE_COUNT - 1} step="1" value={t} data-testid="{prefix}-tone"
          aria-valuetext={rest.name} style:--track={trackOf(Array.from({ length: TONE_COUNT }, (_, i) => tone(ladder, h, i)))} style:--thumb={rest.hex}
          oninput={(e) => slide(slot, "tone", +e.currentTarget.value)}
        />
        <span class="word" aria-hidden="true">{toneWord(ladder, t)}</span>
      </div>
      {#snippet swatches(legendText: string, bytes: number[])}
        <fieldset class="sw-row" role="radiogroup" aria-label={legendText}>
          <legend>{legendText}</legend>
          {#each bytes as sb (sb)}
            {@const s = color(role, sb)}
            <label class="sw" class:special={!s.hex} title={s.name} style:--swatch={s.hex ?? ""} style:--mark={s.hex ? inkOn(s.hex) : "var(--text)"}>
              <input
                type="radio" name="{uid}-{slot}-{legendText}" value={sb} data-testid="{prefix}-swatch-{sb}"
                aria-label={s.kind === "classic" ? `${s.name}, classic` : s.name} checked={byte === sb}
                onchange={() => pick(slot, sb, s.name)}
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

<style>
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
  /* A saucer is wider than an alien, so its tile is. A trail that leaves the tile is cut off. */
  .tile .pic { display: flex; align-items: end; justify-content: center; width: 52px; height: 52px; overflow: hidden; }
  .tile .cap { font-size: 10.5px; line-height: 1.15; text-align: center; max-width: 58px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tiles.wide .tile { width: 72px; }
  .tiles.wide .tile .pic { width: 66px; height: 58px; align-items: center; }
  .tile:hover { background: var(--control); color: var(--text); }
  .tile:has(input:checked) { background: color-mix(in srgb, var(--accent) 20%, transparent); box-shadow: inset 0 0 0 2px var(--accent); }
  .tile:has(input:checked) .cap { font-weight: 650; }
  .tile:has(input:focus-visible) { outline: 2px solid var(--focus); outline-offset: 1px; }

  .picker { display: flex; flex-direction: column; gap: 8px; padding-top: 10px; border-top: 1px solid var(--hairline); }
  .now { display: flex; align-items: center; gap: 8px; }
  .chip { width: 22px; height: 22px; border-radius: 50%; flex: none; box-shadow: 0 0 0 1px var(--border), inset 0 0 0 1px rgba(0, 0, 0, 0.15); }
  .badges { display: flex; flex-wrap: wrap; gap: 4px; margin: 0; padding: 0; list-style: none; }
  .badge { padding: 1px 7px; border-radius: 999px; font-size: 11px; background: var(--surface-2); border: 1px solid var(--border); color: var(--muted); white-space: nowrap; }
  .badge.ok .mark { color: var(--green-text); }
  .badge.bad .mark { color: var(--red-text); }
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
