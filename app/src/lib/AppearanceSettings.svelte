<script lang="ts">
  import { store } from "./store.svelte";
  import { accentChoice, accentPatch } from "./settings";
  import type { AccentChoice, Motion, Settings, TextSize, Theme } from "./settings";
  import type { OthersMarks } from "./marks";
  import { LOOKS, LOOK_LABEL, lookOf, lookPatch } from "./visuals.ts";
  import type { Look } from "./visuals.ts";
  import SaucerSettings from "./SaucerSettings.svelte";

  type Choice<T> = { value: T; label: string };
  const THEMES: Choice<Theme>[] = [
    { value: "system", label: "System" },
    { value: "light", label: "Light" },
    { value: "dark", label: "Dark" },
  ];
  const ACCENTS: Choice<AccentChoice>[] = [
    { value: "album", label: "Album art" },
    { value: "violet", label: "Violet" },
    { value: "blue", label: "Blue" },
    { value: "teal", label: "Teal" },
    { value: "rose", label: "Rose" },
  ];
  const REACTS: Choice<"no" | "little">[] = [
    { value: "no", label: "No" },
    { value: "little", label: "A little" },
  ];
  const MOTIONS: Choice<Motion>[] = [
    { value: "system", label: "System" },
    { value: "reduce", label: "Reduced" },
    { value: "full", label: "Full" },
  ];
  const LOOK_CHOICES: Choice<Look>[] = LOOKS.map((value) => ({ value, label: LOOK_LABEL[value] }));
  const SIZES: Choice<TextSize>[] = [
    { value: "normal", label: "Normal" },
    { value: "large", label: "Large" },
  ];

  const MARKS: Choice<OthersMarks>[] = [
    { value: "theirs", label: "Each member's pick" },
    { value: "ring", label: "Just the ring" },
  ];

  type Key = "theme" | "accent" | "react" | "motion" | "look" | "textSize" | "othersMarks";
  const GROUPS: { key: Key; legend: string; help?: string; choices: Choice<string>[] }[] = [
    { key: "theme", legend: "Theme", help: "System follows your computer's light or dark setting.", choices: THEMES },
    { key: "accent", legend: "Accent color", help: "Album art takes the color from the cover of the song on stage. With no cover, or a gray one, it shows violet.", choices: ACCENTS },
    { key: "react", legend: "Background reacts to the music", help: "With Album art, a glow rises in the background with the bass of the song on stage. Reduced motion holds it still.", choices: REACTS },
    { key: "motion", legend: "Motion", help: "Reduced stops animations. System follows your computer's setting.", choices: MOTIONS },
    { key: "look", legend: "Stage visual", help: "What plays along with the song on the stage card, on this device only. Reduced motion holds a still picture.", choices: LOOK_CHOICES },
    { key: "textSize", legend: "Text size", help: "Large scales the whole window up.", choices: SIZES },
    { key: "othersMarks", legend: "On-stage marks", help: "Your own mark always shows. Reduced motion holds every mark still.", choices: MARKS },
  ];

  // Album art is a field of its own beside the color, and a visual beside the bar style, so older
  // builds still read the color and the style.
  function current(key: Key): string {
    switch (key) {
      case "accent": return accentChoice(store.settings);
      case "look": return lookOf(store.settings);
      case "react": return store.settings.backgroundReacts ? "little" : "no";
      default: return store.settings[key];
    }
  }
  function patch(key: Key, value: string): Partial<Settings> {
    switch (key) {
      case "accent": return accentPatch(value as AccentChoice);
      case "look": return lookPatch(value as Look);
      case "react": return { backgroundReacts: value === "little" };
      default: return { [key]: value } as Partial<Settings>;
    }
  }
  const pick = (key: Key, value: string) => void store.saveSettings(patch(key, value));
</script>

{#each GROUPS as g (g.key)}
  <fieldset class="setting" aria-describedby={g.help ? `settings-${g.key}-help` : undefined}>
    <legend class="setting-label">{g.legend}</legend>
    <div class="choices">
      {#each g.choices as c (c.value)}
        <label>
          <input
            type="radio"
            name={`settings-${g.key}`}
            value={c.value}
            data-testid={`settings-${g.key}-${c.value}`}
            checked={current(g.key) === c.value}
            onchange={() => pick(g.key, c.value)}
          />
          <span>
            {#if g.key === "accent"}<i class="swatch" data-accent={c.value} aria-hidden="true"></i>{/if}
            {c.label}
          </span>
        </label>
      {/each}
    </div>
    {#if g.help}<p class="help" id={`settings-${g.key}-help`}>{g.help}</p>{/if}
  </fieldset>
  {#if g.key === "motion"}<SaucerSettings />{/if}
{/each}

<style>
  fieldset { margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 6px; }
  /* Radio buttons drawn as a segmented control. The input stays in the page, so arrow keys and
     screen readers work as with any radio group. */
  .choices {
    display: inline-flex; flex-wrap: wrap; align-self: flex-start; padding: 3px; gap: 2px;
    background: var(--bg); border: 1px solid var(--border); border-radius: var(--radius-sm);
  }
  .choices label { position: relative; display: flex; }
  .choices input { position: absolute; inset: 0; margin: 0; opacity: 0; cursor: pointer; }
  .choices span {
    display: inline-flex; align-items: center; gap: 6px; min-height: 28px; padding: 0 12px;
    border-radius: 7px; color: var(--muted); font-weight: 500; white-space: nowrap;
  }
  .choices label:hover input:not(:checked) + span { color: var(--text); }
  .choices input:checked + span { background: var(--accent-strong); color: #fff; }
  .choices input:focus-visible + span { outline: 2px solid var(--focus); outline-offset: 2px; }
  .swatch { width: 10px; height: 10px; border-radius: 50%; flex: none; box-shadow: 0 0 0 1px var(--border); }
  .swatch[data-accent="album"] { background: conic-gradient(#f43f5e, #f59e0b, #22c55e, #22d3ee, #8b5cf6, #f43f5e); }
  .swatch[data-accent="violet"] { background: #8b5cf6; }
  .swatch[data-accent="blue"] { background: #3b82f6; }
  .swatch[data-accent="teal"] { background: #14b8a6; }
  .swatch[data-accent="rose"] { background: #f43f5e; }
</style>
