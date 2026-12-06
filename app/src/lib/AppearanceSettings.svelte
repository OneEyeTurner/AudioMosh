<script lang="ts">
  import { store } from "./store.svelte";
  import type { Accent, Motion, Settings, TextSize, Theme } from "./settings";

  type Choice<T> = { value: T; label: string };
  const THEMES: Choice<Theme>[] = [
    { value: "system", label: "System" },
    { value: "light", label: "Light" },
    { value: "dark", label: "Dark" },
  ];
  const ACCENTS: Choice<Accent>[] = [
    { value: "violet", label: "Violet" },
    { value: "blue", label: "Blue" },
    { value: "teal", label: "Teal" },
    { value: "rose", label: "Rose" },
  ];
  const MOTIONS: Choice<Motion>[] = [
    { value: "system", label: "System" },
    { value: "reduce", label: "Reduced" },
    { value: "full", label: "Full" },
  ];
  const SIZES: Choice<TextSize>[] = [
    { value: "normal", label: "Normal" },
    { value: "large", label: "Large" },
  ];

  type Key = "theme" | "accent" | "motion" | "textSize";
  const GROUPS: { key: Key; legend: string; help?: string; choices: Choice<string>[] }[] = [
    { key: "theme", legend: "Theme", help: "System follows your computer's light or dark setting.", choices: THEMES },
    { key: "accent", legend: "Accent color", choices: ACCENTS },
    { key: "motion", legend: "Motion", help: "Reduced stops animations. System follows your computer's setting.", choices: MOTIONS },
    { key: "textSize", legend: "Text size", help: "Large scales the whole window up.", choices: SIZES },
  ];

  const pick = (key: Key, value: string) => void store.saveSettings({ [key]: value } as Partial<Settings>);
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
            checked={store.settings[g.key] === c.value}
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
  .swatch { width: 10px; height: 10px; border-radius: 50%; flex: none; box-shadow: 0 0 0 1px rgba(255, 255, 255, 0.35); }
  .swatch[data-accent="violet"] { background: #8b5cf6; }
  .swatch[data-accent="blue"] { background: #3b82f6; }
  .swatch[data-accent="teal"] { background: #14b8a6; }
  .swatch[data-accent="rose"] { background: #f43f5e; }
</style>
