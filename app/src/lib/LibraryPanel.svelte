<script lang="ts">
  import { onMount, tick } from "svelte";
  import { store } from "./store.svelte";
  import { library } from "./library.svelte";
  import {
    FIRST_DIR,
    fmtBytes,
    fmtDay,
    matches,
    removeQuestion,
    sortEntries,
    suggestRemoval,
    summary,
    type LibraryEntry,
    type SortDir,
    type SortKey,
    type Trim,
  } from "./library";
  import { trapTab } from "./dialog";
  import { heart, librarySong } from "./favorites";
  import { fmtDuration } from "./util";
  import Icon from "./Icon.svelte";
  import Toasts from "./Toasts.svelte";
  import MyMenuAlien from "./MyMenuAlien.svelte";

  let dlg: HTMLDialogElement;
  // Null once the panel closes, which a removal still in flight may outlive.
  let heading: HTMLHeadingElement | null = null;
  let query = $state("");
  let sortKey = $state<SortKey>("added");
  let sortDir = $state<SortDir>("desc");
  /** The entry whose Remove asks first. */
  let confirming = $state<number | null>(null);
  /** The order of the removals the limit warning suggests, while it shows them. */
  let trim = $state<Trim | null>(null);
  let now = $state(Date.now());

  const v = $derived(library.view);
  const inRoom = $derived(store.phase === "room" && store.view !== null);
  const shown = $derived(sortEntries(v.entries.filter((e) => matches(e, query)), sortKey, sortDir));
  const suggestion = $derived(trim ? suggestRemoval(v, store.settings.libraryCapGb, trim) : null);

  onMount(() => {
    dlg.showModal();
    store.dropInto = (paths) => void library.addPaths(paths);
    // "Today" turns into "Yesterday" at midnight.
    const t = setInterval(() => (now = Date.now()), 60_000);
    return () => {
      store.dropInto = null;
      clearInterval(t);
    };
  });

  // Esc and the close button both end here. Focus whichever Library button the page shows now.
  async function onclose() {
    library.open = false;
    store.dragging = false;
    await tick();
    document.querySelector<HTMLElement>('[data-testid="library-button"]')?.focus();
  }

  function sortBy(key: SortKey) {
    if (sortKey === key) sortDir = sortDir === "asc" ? "desc" : "asc";
    else {
      sortKey = key;
      sortDir = FIRST_DIR[key];
    }
  }
  const ariaSort = (key: SortKey) => (sortKey !== key ? "none" : sortDir === "asc" ? "ascending" : "descending");

  /** Deleting a file asks first. Forgetting a local file, or an entry whose file is gone, does
   * not. */
  const asks = (e: LibraryEntry) => e.kind === "download" && !e.missing;
  async function askRemove(e: LibraryEntry) {
    if (!asks(e)) return void remove(e);
    confirming = e.id;
    await tick();
    document.querySelector<HTMLElement>(`[data-testid="library-remove-cancel-${e.id}"]`)?.focus();
  }
  async function remove(e: LibraryEntry) {
    const done = await library.remove([e.id]);
    // Another action on this song still works, and the store said so: leave the row as it is.
    if (!done && library.busy[e.id]) return;
    if (confirming === e.id) confirming = null;
    await tick();
    // The row's buttons go with it.
    if (done) heading?.focus();
    else document.querySelector<HTMLElement>(`[data-testid="library-remove-${e.id}"]`)?.focus();
  }
  async function cancelRemove(e: LibraryEntry) {
    confirming = null;
    await tick();
    document.querySelector<HTMLElement>(`[data-testid="library-remove-${e.id}"]`)?.focus();
  }
  const focusOn = (testid: string) => document.querySelector<HTMLElement>(`[data-testid="${testid}"]`)?.focus();
  /** The suggestion replaces the buttons that asked for it, so focus moves to its Delete. */
  async function suggest(order: Trim) {
    trim = order;
    await tick();
    focusOn("library-trim-confirm");
  }
  async function cancelTrim() {
    const order = trim ?? "oldest";
    trim = null;
    await tick();
    focusOn(`library-trim-${order}`);
  }
  async function trimNow() {
    if (!suggestion?.entries.length) return;
    if (await library.remove(suggestion.entries.map((e) => e.id))) {
      trim = null;
      await tick();
      heading?.focus();
    }
  }
  const songs = (n: number) => (n === 1 ? "1 song" : `${n} songs`);
</script>

{#snippet sortable(key: SortKey, label: string, cls: string)}
  <th scope="col" class={cls} aria-sort={ariaSort(key)}>
    <button type="button" class="sort" data-testid={`library-sort-${key}`} onclick={() => sortBy(key)}>
      {label}<span class="arrow" class:up={sortKey === key && sortDir === "asc"} class:on={sortKey === key}><Icon name="chevron" size={12} /></span>
    </button>
  </th>
{/snippet}

<dialog bind:this={dlg} class="library card" data-testid="library" aria-labelledby="library-title" aria-describedby="library-summary" {onclose} onkeydown={(e) => trapTab(dlg, e)}>
  <header>
    <div class="title">
      <h2 id="library-title" tabindex="-1" bind:this={heading}>Library</h2>
      <span class="summary muted num" id="library-summary" data-testid="library-summary">{summary(v)}</span>
    </div>
    <button type="button" class="icon-btn" data-testid="library-close" aria-label="Close library" onclick={() => dlg.close()}><Icon name="close" /></button>
  </header>

  <div class="tools">
    <label class="search">
      <Icon name="search" size={14} />
      <span class="sr-only">Search the library</span>
      <input class="input" type="search" data-testid="library-search" placeholder="Search titles, artists, sources" bind:value={query} autocomplete="off" spellcheck="false" />
    </label>
    <!-- Never disabled while it works: a disabled button drops the keyboard focus. -->
    <button type="button" class="btn btn-sm btn-primary" data-testid="library-add" aria-busy={library.adding} onclick={() => void library.addFiles()}>
      {#if library.adding}<span class="spinner"></span>Adding{:else}<Icon name="plus" size={14} />Add files{/if}
    </button>
  </div>

  {#if library.over}
    <div class="over" role="group" aria-labelledby="library-over" data-testid="library-over">
      <p class="warn"><Icon name="warning" size={14} /><span id="library-over">Saved downloads use <span class="num">{fmtBytes(v.downloadBytes)}</span>, over your {store.settings.libraryCapGb} GB limit. Nothing is removed until you choose.</span></p>
      {#if suggestion}
        <p class="muted">Remove {songs(suggestion.entries.length)} ({fmtBytes(suggestion.freed)}), the {trim} first:</p>
        <ul class="trim" data-testid="library-trim">
          {#each suggestion.entries as e (e.id)}<li><bdi class="trunc">{e.title}</bdi><span class="num muted">{fmtBytes(e.bytes)}</span></li>{/each}
        </ul>
        <div class="actions">
          <button type="button" class="btn btn-sm btn-danger solid" data-testid="library-trim-confirm" disabled={!suggestion.entries.length} onclick={() => void trimNow()}>Delete {songs(suggestion.entries.length)}</button>
          <button type="button" class="btn btn-sm" data-testid="library-trim-cancel" onclick={() => void cancelTrim()}>Cancel</button>
        </div>
      {:else}
        <div class="actions">
          <button type="button" class="btn btn-sm" data-testid="library-trim-oldest" onclick={() => void suggest("oldest")}>Suggest the oldest</button>
          <button type="button" class="btn btn-sm" data-testid="library-trim-largest" onclick={() => void suggest("largest")}>Suggest the largest</button>
        </div>
      {/if}
    </div>
  {/if}

  {#if !library.loaded}
    <p class="muted" role="status">Loading your library…</p>
  {:else if !v.entries.length}
    <div class="empty" data-testid="library-empty">
      <Icon name="library" size={22} />
      <p>Your library is empty.</p>
      <p class="muted">Press Add files or drop audio files here. They stay where they are on your computer. To keep songs from links too, turn on Save every download in Settings.</p>
    </div>
  {:else}
    <div class="scroll">
      <table data-testid="library-table">
        <thead>
          <tr>
            {@render sortable("title", "Title", "c-title")}
            {@render sortable("length", "Length", "c-num")}
            {@render sortable("size", "Size", "c-num")}
            {@render sortable("source", "Source", "c-src")}
            {@render sortable("added", "Added", "c-day")}
            {@render sortable("played", "Last played", "c-day")}
            <th scope="col" class="c-act"><span class="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>
          {#each shown as e (e.id)}
            {@const busy = !!library.busy[e.id]}
            {@const h = heart(store.favorites, librarySong(e))}
            <tr data-testid={`library-entry-${e.id}`} data-kind={e.kind} class:missing={e.missing}>
              <td class="c-title">
                <div class="cell">
                  <span class="name trunc"><bdi>{e.title}</bdi></span>
                  {#if e.missing}<span class="chip warn" data-testid={`library-missing-${e.id}`}>File missing</span>
                  {:else if e.artist || e.fileName}<span class="sub muted trunc"><bdi>{e.artist ?? e.fileName}</bdi></span>{/if}
                </div>
              </td>
              <td class="c-num num">{fmtDuration(e.durationMs)}</td>
              <td class="c-num num" data-testid={`library-size-${e.id}`}>{e.missing ? "–" : fmtBytes(e.bytes)}</td>
              <td class="c-src trunc"><bdi>{e.source}</bdi></td>
              <td class="c-day">{fmtDay(e.addedMs, now)}</td>
              <td class="c-day">{fmtDay(e.playedMs, now)}</td>
              <td class="c-act">
                {#if h.show}
                  <button
                    type="button"
                    class="icon-btn heart"
                    data-testid={`library-favorite-${e.id}`}
                    aria-pressed={h.on}
                    aria-label={h.label}
                    title={h.tip}
                    aria-busy={store.favoriteBusy}
                    onclick={() => void store.toggleLibraryFavorite(e)}><Icon name="heart" /></button>
                {/if}
                <button
                  type="button"
                  class="btn btn-sm"
                  data-testid={`library-queue-${e.id}`}
                  disabled={!inRoom || e.missing}
                  aria-busy={busy}
                  title={!inRoom ? "Join or host a room to queue songs" : e.missing ? "The file is missing" : undefined}
                  aria-label={`Queue ${e.title}`}
                  onclick={() => void library.queue(e)}>Queue</button>
                <button type="button" class="icon-btn" data-testid={`library-remove-${e.id}`} aria-label={`Remove ${e.title} from your library`} aria-expanded={asks(e) ? confirming === e.id : undefined} title="Remove" aria-busy={busy} onclick={() => void (confirming === e.id ? cancelRemove(e) : askRemove(e))}><Icon name="trash" /></button>
              </td>
            </tr>
            {#if confirming === e.id}
              <tr class="ask">
                <td colspan="7">
                  <div class="confirm" role="group" aria-labelledby={`library-q-${e.id}`}>
                    <span id={`library-q-${e.id}`}>{removeQuestion(e)}</span>
                    <button type="button" class="btn btn-sm btn-danger solid" data-testid={`library-remove-confirm-${e.id}`} aria-busy={busy} onclick={() => void remove(e)}>Delete</button>
                    <button type="button" class="btn btn-sm" data-testid={`library-remove-cancel-${e.id}`} onclick={() => void cancelRemove(e)}>Cancel</button>
                  </div>
                </td>
              </tr>
            {/if}
          {:else}
            <tr><td colspan="7" class="none muted" data-testid="library-no-match">No songs match “<bdi>{query.trim()}</bdi>”.</td></tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}

  <footer class="muted">
    <span data-testid="library-keep-state">Saving downloads is {store.settings.keepDownloads ? "on" : "off"}.</span>
    <button type="button" class="linkish" data-testid="library-settings-link" onclick={() => { library.open = false; store.settingsAt = "library"; store.settingsOpen = true; }}>Change in Settings</button>
  </footer>

  {#if store.dragging}
    <div class="drop" aria-hidden="true">
      <Icon name="upload" size={28} />
      <p>Drop to add to your library</p>
    </div>
  {/if}

  <Toasts />
  <MyMenuAlien />
</dialog>

<style>
  .library {
    width: min(900px, calc(100vw - 32px)); max-height: calc(100vh - 32px); padding: 18px; margin: auto;
    display: flex; flex-direction: column; gap: 12px; position: relative;
    color: var(--text); box-shadow: var(--shadow); overflow: hidden;
  }
  .library:not([open]) { display: none; }
  .library::backdrop { background: rgba(5, 6, 10, 0.6); backdrop-filter: blur(3px); }
  header { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  .title { display: flex; align-items: baseline; gap: 12px; min-width: 0; }
  h2 { margin: 0; font-size: 17px; }
  h2:focus { outline: none; }
  .summary { font-size: 13px; }
  .tools { display: flex; gap: 8px; align-items: center; }
  .search { flex: 1; position: relative; display: flex; align-items: center; }
  .search > :global(svg) { position: absolute; left: 10px; color: var(--muted); pointer-events: none; }
  .search input { padding-left: 30px; min-height: 32px; }
  .over { display: flex; flex-direction: column; gap: 8px; padding: 10px 12px; border: 1px solid var(--amber); background: var(--amber-bg); border-radius: var(--radius-sm); font-size: 13px; }
  .over .warn { display: flex; gap: 8px; align-items: flex-start; color: var(--amber-text); }
  .over .warn > :global(svg) { flex: none; margin-top: 2px; }
  .trim { display: flex; flex-direction: column; gap: 2px; max-height: 120px; overflow: auto; }
  .trim li { display: flex; justify-content: space-between; gap: 12px; }
  .actions { display: flex; gap: 8px; flex-wrap: wrap; }
  .scroll { overflow: auto; min-height: 0; flex: 1 1 auto; border: 1px solid var(--border); border-radius: var(--radius-sm); }
  table { width: 100%; border-collapse: collapse; table-layout: fixed; font-size: 13px; }
  thead th { position: sticky; top: 0; z-index: 1; background: var(--surface-2); text-align: left; font-weight: 500; border-bottom: 1px solid var(--border); padding: 0; }
  th .sort { display: flex; align-items: center; gap: 4px; width: 100%; padding: 8px 10px; background: transparent; border: 0; color: var(--muted); font-weight: 500; cursor: pointer; }
  th .sort:hover { color: var(--text); }
  th[aria-sort="ascending"] .sort, th[aria-sort="descending"] .sort { color: var(--text); }
  .arrow { display: inline-flex; visibility: hidden; transition: transform 0.12s; }
  .arrow.on { visibility: visible; }
  .arrow.up { transform: rotate(180deg); }
  td { padding: 6px 10px; border-bottom: 1px solid var(--border); vertical-align: middle; }
  tbody tr:last-child td { border-bottom: 0; }
  tbody tr:hover { background: var(--surface-2); }
  .c-title { width: auto; }
  .c-num { width: 84px; text-align: right; }
  th.c-num .sort { justify-content: flex-end; }
  .c-src { width: 104px; }
  .c-day { width: 104px; white-space: nowrap; }
  .c-act { width: 164px; text-align: right; white-space: nowrap; }
  .cell { display: flex; flex-direction: column; gap: 1px; min-width: 0; }
  .name { font-weight: 500; }
  .sub { font-size: 12px; }
  tr.missing .name { color: var(--muted); }
  .chip.warn { align-self: flex-start; color: var(--amber-text); border-color: var(--amber); background: var(--amber-bg); }
  .c-act .icon-btn { vertical-align: middle; }
  .heart[aria-pressed="true"] { color: var(--red-text); }
  .heart[aria-pressed="true"] :global(svg) { fill: currentColor; }
  tr.ask td { background: var(--surface-2); }
  .confirm { display: flex; align-items: center; justify-content: flex-end; gap: 8px; flex-wrap: wrap; }
  .confirm span { margin-right: auto; }
  .none { text-align: center; padding: 18px; }
  .empty { display: flex; flex-direction: column; align-items: center; gap: 4px; padding: 26px 12px; text-align: center; color: var(--muted); border: 1px dashed var(--border); border-radius: var(--radius-sm); }
  .empty p:first-of-type { color: var(--text); font-weight: 500; }
  .empty p { max-width: 52ch; }
  footer { display: flex; gap: 8px; align-items: center; font-size: 12px; }
  .linkish { background: none; border: 0; padding: 0; color: var(--accent-text); text-decoration: underline; cursor: pointer; font-size: 12px; }
  .drop {
    position: absolute; inset: 8px; z-index: 5; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 8px;
    border: 2px dashed var(--accent); border-radius: var(--radius); background: var(--surface); color: var(--accent-text);
    font-size: 16px; font-weight: 700; pointer-events: none;
  }
</style>
