<script lang="ts">
  // How much your alien says on its own, and whether bubbles show here. Under the maker in the
  // "Your alien" group of Settings, Profile.
  import { store } from "./store.svelte";
  import type { Chatter } from "./settings";

  const LEVELS: { value: Chatter; label: string }[] = [
    { value: "off", label: "Off" },
    { value: "rare", label: "Rare" },
    { value: "lively", label: "Lively" },
  ];
</script>

<div class="chatter">
  <fieldset class="setting" aria-describedby="settings-chatter-help">
    <legend class="setting-label">Your alien talks on its own</legend>
    <div class="choices">
      {#each LEVELS as c (c.value)}
        <label>
          <input
            type="radio"
            name="settings-chatter"
            value={c.value}
            data-testid={`settings-chatter-${c.value}`}
            checked={store.settings.chatter === c.value}
            onchange={() => void store.saveSettings({ chatter: c.value })}
          />
          <span>{c.label}</span>
        </label>
      {/each}
    </div>
    <p class="help" id="settings-chatter-help">
      It quips when a new song starts or the stage empties, and now and then answers another alien. Rare is about once in
      five minutes at most, Lively once in two. Off keeps it quiet and hides the other aliens' quips here; typed words
      still show.
    </p>
  </fieldset>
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
  fieldset { margin: 0; padding: 0; border: 0; min-width: 0; }
  legend { padding: 0; margin-bottom: 6px; }
  .choices {
    display: inline-flex; flex-wrap: wrap; align-self: flex-start; padding: 3px; gap: 2px;
    background: var(--bg); border: 1px solid var(--border); border-radius: var(--radius-sm);
  }
  .choices label { position: relative; display: flex; }
  .choices input { position: absolute; inset: 0; margin: 0; opacity: 0; cursor: pointer; }
  .choices span {
    display: inline-flex; align-items: center; min-height: 28px; padding: 0 12px;
    border-radius: 7px; color: var(--muted); font-weight: 500; white-space: nowrap;
  }
  .choices label:hover input:not(:checked) + span { color: var(--text); }
  .choices input:checked + span { background: var(--accent-strong); color: #fff; }
  .choices input:focus-visible + span { outline: 2px solid var(--focus); outline-offset: 2px; }
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
</style>
