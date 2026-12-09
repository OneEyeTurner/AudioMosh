<script lang="ts">
  import { store } from "./store.svelte";
  import { library } from "./library.svelte";
  import { CAP_OPTIONS, fmtBytes } from "./library";

  const cap = $derived(store.settings.libraryCapGb);

  function pickCap(value: string) {
    void store.saveSettings({ libraryCapGb: value === "" ? null : Number(value) });
  }
</script>

<!-- The Downloads group of the Library category in Settings.svelte. -->
<label class="check">
  <input
    type="checkbox"
    data-testid="library-keep"
    checked={store.settings.keepDownloads}
    onchange={(e) => void store.saveSettings({ keepDownloads: e.currentTarget.checked })}
  />
  <span>
    <span class="setting-label">Save every download to my library</span>
    <span class="help">Songs from links stay on this computer after they play, so you can queue them again without downloading them. Off: a download is deleted once it leaves the queue, unless it repeats. Files you add from your computer are always listed, never copied.</span>
  </span>
</label>

<div class="setting">
  <label class="setting-label" for="settings-library-cap">Library limit</label>
  <select class="input" id="settings-library-cap" data-testid="library-cap" value={cap === null ? "" : String(cap)} onchange={(e) => pickCap(e.currentTarget.value)} aria-describedby="library-cap-help">
    <option value="">No limit</option>
    {#each CAP_OPTIONS as gb (gb)}<option value={String(gb)}>{gb} GB</option>{/each}
  </select>
  <span class="help" id="library-cap-help">
    Past the limit, Library suggests saved downloads to remove. Nothing is deleted without you.
    {#if library.loaded}Saved downloads use <span class="num" data-testid="library-download-bytes">{fmtBytes(library.view.downloadBytes)}</span>.{/if}
  </span>
</div>
<button type="button" class="btn btn-sm open" data-testid="library-open-from-settings" onclick={() => { store.settingsAt = null; store.settingsOpen = false; library.show(); }}>Open Library</button>

<style>
  .check { display: flex; align-items: flex-start; gap: 10px; font-size: 13px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  select { max-width: 200px; }
  .open { align-self: flex-start; }
</style>
