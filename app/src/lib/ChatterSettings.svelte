<script lang="ts">
  // Your alien's temperament, as a row in Settings, Profile: its title, what it is made of and the
  // tint of its bubbles, with a button that opens the same sheet the status bar does. It replaces
  // "Your alien talks on its own": Silent is Off, Rare is Rare, Lively is Lively. Whether bubbles
  // show here stays a checkbox of its own.
  import { store } from "./store.svelte";
  import { DEFAULT_TEMPERAMENT, DEFAULT_TINT, summary, tintSummary, titleOf } from "./feelings";

  const temperament = $derived(store.settings.temperament ?? DEFAULT_TEMPERAMENT);
  const tint = $derived(store.settings.bubbleTint ?? DEFAULT_TINT);
</script>

<div class="chatter">
  <div class="temper" data-testid="settings-temperament" role="group" aria-labelledby="settings-temper-label">
    <div class="what">
      <span class="setting-label" id="settings-temper-label">Temperament</span>
      <p class="title" data-testid="settings-temper-title">{titleOf(temperament)}</p>
      <p class="help" data-testid="settings-temper-summary">{summary(temperament)}. {tintSummary(tint)}</p>
    </div>
    <button
      type="button"
      class="btn btn-sm"
      data-testid="settings-temper-open"
      aria-haspopup="dialog"
      onclick={(e) => store.openTemper(e.currentTarget)}
    >Tweak temperament…</button>
    <p class="help note">
      How much your alien says on its own, which feelings it has, when the room wins it over and how hard it dances. Silent
      keeps it quiet and hides the other aliens' quips here; typed words still show.
    </p>
  </div>
  <label class="check">
    <input
      type="checkbox"
      data-testid="settings-bubbles"
      checked={store.settings.bubbles}
      onchange={(e) => void store.saveSettings({ bubbles: e.currentTarget.checked })}
    />
    <span>
      <span class="setting-label">Show speech bubbles</span>
      <span class="help">Words, quips and answers over each alien. Reactions show either way.</span>
    </span>
  </label>
</div>

<style>
  .chatter { display: flex; flex-direction: column; gap: 14px; margin-top: 16px; }
  .temper {
    display: grid; grid-template-columns: minmax(0, 1fr) auto; gap: 6px 16px; align-items: center;
    padding: 12px 14px; border: 1px solid var(--hairline); border-radius: var(--radius-sm); background: var(--row);
  }
  .title { margin: 2px 0 0; font-size: 15px; font-weight: 650; }
  .note { grid-column: 1 / -1; }
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
</style>
