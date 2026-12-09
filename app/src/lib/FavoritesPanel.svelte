<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { store } from "./store.svelte";
  import { library } from "./library.svelte";
  import { favorites } from "./favorites.svelte";
  import { mainAction, matchesQuery, queryWords, revealRow, sortFavorites, visibleRange, type FavoriteSort, type FavoriteView } from "./favorites";
  import { trapTab } from "./dialog";
  import { fmtMegabytes } from "./util";
  import FavoriteRow from "./FavoriteRow.svelte";
  import Icon from "./Icon.svelte";
  import Toasts from "./Toasts.svelte";

  /** Every row is this tall, so the rows in view are arithmetic. */
  const ROW_H = 56;
  /** Rows drawn past the edge of the list on each side. */
  const OVERSCAN = 6;
  const SORTS: { by: FavoriteSort; label: string }[] = [
    { by: "newest", label: "Newest" },
    { by: "title", label: "Title" },
    { by: "artist", label: "Artist" },
  ];

  let dlg: HTMLDialogElement;
  let search: HTMLInputElement;
  let listEl = $state<HTMLDivElement>();
  let query = $state("");
  let selected = $state.raw<ReadonlySet<string>>(new Set());
  /** Where Shift extends the selection from. */
  let anchor: string | null = null;
  /** The row the keys act on. Null means the first. */
  let activeKey = $state<string | null>(null);
  /** The last key moved the highlight, so it shows. A click hides it. */
  let kb = $state(false);
  let scrollTop = $state(0);
  let viewport = $state(0);

  const inRoom = $derived(store.phase === "room" && store.view !== null);
  const words = $derived(queryWords(query));
  const shown = $derived(sortFavorites(store.favorites.filter((f) => matchesQuery(f, words)), favorites.sort));
  const total = $derived(store.favorites.length);
  const span = $derived(visibleRange(scrollTop, viewport, ROW_H, shown.length, OVERSCAN));
  const rows = $derived(shown.slice(span.start, span.end));
  const activeAt = $derived.by(() => {
    const at = activeKey === null ? -1 : shown.findIndex((f) => f.key === activeKey);
    return at >= 0 ? at : shown.length ? 0 : -1;
  });
  const chosen = $derived(shown.filter((f) => selected.has(f.key)));
  /** What a key or the bar acts on: the selection, else the highlighted song. */
  const targets = $derived(chosen.length ? chosen : activeAt >= 0 ? [shown[activeAt]] : []);
  const entries = $derived(library.view.entries);
  const queueable = $derived(chosen.filter((f) => mainAction(f, entries, inRoom).kind !== "copy").length);
  const summary = $derived(!total ? "" : words.length ? `${shown.length} of ${total}` : total === 1 ? "1 song" : `${total} songs`);
  const oneLink = $derived(chosen.length === 1 && chosen[0].link ? chosen[0] : null);

  onMount(() => {
    dlg.showModal();
    // showModal focuses the close button, which comes first. A search starts here.
    search.focus();
    // A drop over the manager must not queue files the user cannot see land.
    store.dropInto = () => store.toast("Close Favorites to add files.", "info");
    return () => {
      store.dropInto = null;
    };
  });

  // The selection keeps only the songs still shown: a narrower search drops the rest.
  $effect.pre(() => {
    const keys = new Set(shown.map((f) => f.key));
    if ([...selected].some((k) => !keys.has(k))) selected = new Set([...selected].filter((k) => keys.has(k)));
  });

  // Undo selects what it put back, whether the toast's button or Ctrl+Z asked.
  $effect(() => {
    const keys = favorites.restored;
    if (!keys) return;
    favorites.restored = null;
    untrack(() => {
      selected = new Set(keys);
      anchor = keys[0] ?? null;
      activeKey = keys[0] ?? null;
    });
    void tick().then(() => reveal());
  });

  // Esc and the close button both end here. Focus goes back to the Favorites button the page shows
  // now, which may be the stage card's or the lobby's.
  async function onclose() {
    favorites.close();
    await tick();
    document.querySelector<HTMLElement>('[data-testid="favorites-button"]')?.focus();
  }

  function reveal() {
    if (!listEl || activeAt < 0) return;
    listEl.scrollTop = revealRow(activeAt, listEl.scrollTop, listEl.clientHeight, ROW_H);
    scrollTop = listEl.scrollTop;
  }

  function setActive(at: number) {
    activeKey = shown[at]?.key ?? null;
    reveal();
  }

  /** A new search or sort starts at the first song. */
  function restart() {
    activeKey = null;
    anchor = null;
    if (listEl) listEl.scrollTop = 0;
    scrollTop = 0;
  }

  function setQuery(q: string, focus = false) {
    query = q;
    restart();
    if (focus) search.focus();
  }

  function sortBy(by: FavoriteSort) {
    favorites.sort = by;
    restart();
  }

  function clearSelection() {
    selected = new Set();
    listEl?.focus();
  }
  function toggle(key: string) {
    const next = new Set(selected);
    if (!next.delete(key)) next.add(key);
    selected = next;
    anchor = key;
  }
  /** The songs from the anchor to `at`, both ends in. */
  function between(at: number): string[] {
    const from = anchor === null ? -1 : shown.findIndex((f) => f.key === anchor);
    const a = from >= 0 ? from : Math.max(0, activeAt);
    return shown.slice(Math.min(a, at), Math.max(a, at) + 1).map((f) => f.key);
  }

  function move(to: number, extend: boolean) {
    if (!shown.length) return;
    const at = Math.max(0, Math.min(shown.length - 1, to));
    if (extend) {
      anchor ??= shown[Math.max(0, activeAt)].key;
      selected = new Set(between(at));
    } else anchor = shown[at].key;
    setActive(at);
  }

  async function removeNow(list: FavoriteView[]) {
    if (!list.length) return;
    // The highlight stays where it is, or moves to the song that takes its place.
    const gone = new Set(list.map((f) => f.key));
    const near = [...shown.slice(activeAt), ...shown.slice(0, Math.max(0, activeAt)).reverse()].find((f) => !gone.has(f.key));
    if (!(await favorites.remove(list))) return;
    selected = new Set();
    anchor = null;
    activeKey = near?.key ?? null;
    await tick();
    // A button that was pressed goes with the selection bar, which takes the focus with it.
    const at = document.activeElement;
    if (!at || at === document.body || at === dlg) (listEl ?? search).focus();
    reveal();
  }

  function run(act: string, list: FavoriteView[]) {
    if (!list.length) return;
    if (act === "queue") void favorites.queue(list, inRoom);
    else if (act === "copy") void favorites.copy(list);
    else if (act === "open") void favorites.openLink(list[0]);
    else if (act === "remove") void removeNow(list);
  }

  function onSearchKey(e: KeyboardEvent) {
    if (e.key === "ArrowDown" && shown.length) {
      e.preventDefault();
      kb = true;
      listEl?.focus();
      setActive(Math.max(0, activeAt));
    } else if (e.key === "Enter" && shown.length) {
      e.preventDefault();
      void favorites.main([shown[Math.max(0, activeAt)]], inRoom);
    }
  }

  function onListKey(e: KeyboardEvent) {
    const mod = e.ctrlKey || e.metaKey;
    const k = e.key;
    const page = Math.max(1, Math.floor(viewport / ROW_H) - 1);
    kb = true;
    const go = (to: number) => {
      e.preventDefault();
      move(to, e.shiftKey);
    };
    if (k === "ArrowDown") go(activeAt + 1);
    else if (k === "ArrowUp") {
      if (activeAt <= 0 && !e.shiftKey) {
        e.preventDefault();
        search.focus();
        search.select();
      } else go(activeAt - 1);
    } else if (k === "Home") go(0);
    else if (k === "End") go(shown.length - 1);
    else if (k === "PageDown") go(activeAt + page);
    else if (k === "PageUp") go(activeAt - page);
    else if (k === " ") {
      e.preventDefault();
      if (activeAt >= 0) toggle(shown[activeAt].key);
    } else if (k === "Enter") {
      e.preventDefault();
      void favorites.main(targets, inRoom);
    } else if (k === "Delete" || k === "Backspace") {
      e.preventDefault();
      void removeNow(targets);
    } else if (mod && k.toLowerCase() === "a") {
      e.preventDefault();
      selected = new Set(shown.map((f) => f.key));
    } else if (mod && k.toLowerCase() === "c") {
      e.preventDefault();
      void favorites.copy(targets);
    } else if ([...k].length === 1 && !mod && !e.altKey) {
      // Typing anywhere in the list searches.
      e.preventDefault();
      setQuery(query + k, true);
    }
  }

  function onListClick(e: MouseEvent) {
    if (!(e.target instanceof Element)) return;
    const row = e.target.closest<HTMLElement>("[data-key]");
    const f = shown.find((x) => x.key === row?.dataset.key);
    if (!row || !f) return;
    kb = false;
    const act = e.target.closest<HTMLElement>("[data-act]")?.dataset.act;
    activeKey = f.key;
    if (act && act !== "check") return run(act, [f]);
    if (act || e.ctrlKey || e.metaKey) toggle(f.key);
    else if (e.shiftKey) selected = new Set([...selected, ...between(shown.indexOf(f))]);
    else if (selected.size) toggle(f.key);
    else anchor = f.key;
    listEl?.focus({ preventScroll: true });
  }

  function onListDouble(e: MouseEvent) {
    const at = e.target;
    if (!(at instanceof Element) || at.closest("[data-act]")) return;
    const f = shown.find((x) => x.key === at.closest<HTMLElement>("[data-key]")?.dataset.key);
    if (f) void favorites.main([f], inRoom);
  }

  function onKey(e: KeyboardEvent) {
    trapTab(dlg, e);
    if (e.key === "Escape") {
      e.preventDefault();
      if (selected.size) selected = new Set();
      else if (query) setQuery("", true);
      else dlg.close();
    } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z" && favorites.undoable && !(e.target === search && search.value)) {
      e.preventDefault();
      void favorites.undo();
    }
  }

  const fetching = $derived(store.fetching);
  // Cancel goes with the progress, so the focus moves to the list it came from.
  function cancelFetch() {
    void store.cancelUrl();
    (listEl ?? search).focus();
  }
</script>

<dialog bind:this={dlg} class="favorites card" data-testid="favorites" aria-labelledby="favorites-title" aria-describedby="favorites-summary" {onclose} onkeydown={onKey}>
  <header>
    <div class="title">
      <h2 id="favorites-title" tabindex="-1">Favorites</h2>
      <span class="summary muted num" id="favorites-summary" data-testid="favorites-summary">{summary}</span>
    </div>
    <button type="button" class="icon-btn" data-testid="favorites-close" aria-label="Close favorites" onclick={() => dlg.close()}><Icon name="close" size={16} /></button>
  </header>

  <div class="tools">
    <label class="search">
      <Icon name="search" size={15} />
      <span class="sr-only">Search your favorites</span>
      <input
        class="input"
        type="search"
        data-testid="favorites-search"
        placeholder="Search titles and artists"
        autocomplete="off"
        spellcheck="false"
        aria-controls="favorites-list"
        value={query}
        bind:this={search}
        oninput={() => setQuery(search.value)}
        onkeydown={onSearchKey}
      />
      {#if query}
        <button type="button" class="icon-btn clear" data-testid="favorites-clear" aria-label="Clear the search" onclick={() => setQuery("", true)}><Icon name="close" size={14} /></button>
      {/if}
    </label>
    <span class="sortlab">
      <span class="muted" id="favorites-sort-label">Sort</span>
      <span class="seg" role="group" aria-labelledby="favorites-sort-label">
        {#each SORTS as s (s.by)}
          <button type="button" data-testid={`favorites-sort-${s.by}`} aria-pressed={favorites.sort === s.by} onclick={() => sortBy(s.by)}>{s.label}</button>
        {/each}
      </span>
    </span>
  </div>

  {#if !total}
    <div class="empty" data-testid="favorites-empty">
      <span class="halo"><Icon name="heart" size={28} /></span>
      <b>No favorites yet</b>
      <span>Press <Icon name="heart" size={13} /> on the stage card while a song plays, and it shows here with its cover. Favorites stay on this computer.</span>
    </div>
  {:else if !shown.length}
    <div class="empty none" data-testid="favorites-no-match">
      <b>No favorites match “<bdi>{query.trim()}</bdi>”</b>
      <span>Search looks at titles and artists, without case or accents.</span>
      <button type="button" class="btn btn-sm" data-testid="favorites-clear-search" onclick={() => setQuery("", true)}>Clear the search</button>
    </div>
  {:else}
    <!-- Rows share one height, so only the ones in view are drawn, with spacers for the rest. The
         option buttons are for the pointer: the keys and the bar below do the same. -->
    <div
      class="list"
      class:kb
      class:selecting={selected.size > 0}
      id="favorites-list"
      role="listbox"
      tabindex="0"
      aria-multiselectable="true"
      aria-label="Favorites"
      aria-activedescendant={activeAt >= 0 ? `favorites-row-${activeAt}` : undefined}
      data-testid="favorites-list"
      style:--rowh={`${ROW_H}px`}
      bind:this={listEl}
      bind:clientHeight={viewport}
      onscroll={() => (scrollTop = listEl?.scrollTop ?? 0)}
      onkeydown={onListKey}
      onclick={onListClick}
      ondblclick={onListDouble}
      onmousedown={(e) => e.target instanceof Element && e.target.closest("button") && e.preventDefault()}
    >
      <div style:height={`${span.before}px`} aria-hidden="true"></div>
      {#each rows as f, i (f.key)}
        <FavoriteRow
          {f}
          pos={span.start + i}
          size={shown.length}
          {words}
          cover={favorites.covers[f.key]}
          active={span.start + i === activeAt}
          selected={selected.has(f.key)}
          {entries}
          {inRoom}
        />
      {/each}
      <div style:height={`${span.after}px`} aria-hidden="true"></div>
    </div>
  {/if}

  <p class="sr-only" role="status">{words.length ? (shown.length ? `${shown.length} favorites match.` : "No favorites match.") : ""}</p>

  <footer>
    {#if chosen.length}
      <div class="bar" data-testid="favorites-selection">
        <label class="selinfo">
          <input
            type="checkbox"
            aria-label="Select every shown song"
            checked={chosen.length === shown.length}
            indeterminate={chosen.length < shown.length}
            onchange={(e) => (selected = e.currentTarget.checked ? new Set(shown.map((f) => f.key)) : new Set())}
          />
          <span data-testid="favorites-selected">{chosen.length === 1 ? "1 song" : `${chosen.length} songs`} selected</span>
        </label>
        <button type="button" class="btn btn-sm quiet" data-testid="favorites-select-clear" onclick={clearSelection}>Clear</button>
        <span class="selacts">
          <button
            type="button"
            class="btn btn-sm btn-primary"
            data-testid="favorites-queue"
            aria-disabled={!inRoom || !queueable}
            title={!inRoom ? "Join or host a room to queue songs" : !queueable ? "None of these has a link or a library file" : undefined}
            onclick={() => run("queue", chosen)}
          ><Icon name="queue" size={14} />Queue{queueable && queueable < chosen.length ? ` ${queueable}` : ""}</button>
          <button
            type="button"
            class="btn btn-sm"
            data-testid="favorites-open-link"
            aria-disabled={!oneLink}
            title={oneLink ? `Open ${oneLink.link?.host} in your browser` : "Select one song that has a link"}
            onclick={() => oneLink && run("open", [oneLink])}
          ><Icon name="external" size={14} />Open link</button>
          <button type="button" class="btn btn-sm" data-testid="favorites-copy" onclick={() => run("copy", chosen)}><Icon name="copy" size={14} />Copy</button>
          <button type="button" class="btn btn-sm btn-danger" data-testid="favorites-remove" onclick={() => run("remove", chosen)}><Icon name="trash" size={14} />Remove</button>
        </span>
      </div>
    {:else}
      <span class="hint muted">
        <span><kbd>↑</kbd><kbd>↓</kbd>move</span><span><kbd>Enter</kbd>{inRoom ? "queue" : "copy"}</span><span><kbd>Space</kbd>select</span><span><kbd>Del</kbd>remove</span><span><kbd>Esc</kbd>close</span>
      </span>
    {/if}
    {#if fetching}
      <span class="fetching muted" data-testid="favorites-fetching">
        <span class="spinner"></span>
        {#if !fetching.bytes && !fetching.title}Getting the link…{:else}Downloading{#if fetching.title}<bdi class="trunc">{fetching.title}</bdi>{/if}{#if fetching.bytes}<span class="num">· {fmtMegabytes(fetching.bytes)}</span>{/if}{/if}
        <button type="button" class="btn btn-sm" data-testid="favorites-cancel" onclick={cancelFetch}>Cancel</button>
      </span>
    {/if}
  </footer>

  <Toasts />
</dialog>

<style>
  .favorites {
    width: min(780px, calc(100vw - 32px)); height: min(640px, calc(100vh - 32px)); max-width: none; max-height: none;
    padding: 18px 18px 0; margin: auto; display: flex; flex-direction: column; gap: 12px; position: relative;
    color: var(--text); box-shadow: var(--shadow); overflow: hidden;
  }
  .favorites:not([open]) { display: none; }
  .favorites::backdrop { background: rgba(5, 6, 10, 0.6); backdrop-filter: blur(3px); }
  /* Toasts sit in the dialog, above the footer, so they never cover its buttons. */
  .favorites :global(.toasts) { position: absolute; bottom: 64px; }
  header { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  .title { display: flex; align-items: baseline; gap: 12px; min-width: 0; }
  h2 { margin: 0; font-size: 17px; }
  h2:focus { outline: none; }
  .summary { font-size: 13px; }
  .tools { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  .search { flex: 1 1 260px; position: relative; display: flex; align-items: center; }
  .search > :global(svg) { position: absolute; left: 12px; color: var(--muted); pointer-events: none; }
  .search .input { padding-left: 34px; padding-right: 36px; }
  .search .input::-webkit-search-cancel-button { display: none; }
  .clear { position: absolute; right: 4px; width: 28px; height: 28px; }
  .sortlab { display: inline-flex; align-items: center; gap: 8px; font-size: 13px; }

  .list { flex: 1; min-height: 0; overflow: auto; margin: 0 -8px; padding: 0 8px 10px; outline: none; }
  .list:focus-visible { outline: none; }
  .empty { margin: auto; display: flex; flex-direction: column; align-items: center; gap: 6px; text-align: center; padding: 30px 16px; color: var(--muted); max-width: 46ch; }
  .empty b { color: var(--text); font-size: 15px; }
  .empty :global(svg) { vertical-align: -2px; }
  .halo { width: 64px; height: 64px; border-radius: 50%; display: grid; place-items: center; background: color-mix(in srgb, var(--accent) 14%, transparent); color: var(--accent-text); margin-bottom: 6px; }
  .none .btn { margin-top: 6px; }

  footer { flex: none; min-height: 52px; margin: 0 -18px; padding: 8px 18px; border-top: 1px solid var(--hairline); display: flex; align-items: center; gap: 10px; font-size: 12.5px; flex-wrap: wrap; }
  .hint { display: flex; flex-wrap: wrap; gap: 4px 12px; align-items: center; }
  .hint > span { display: inline-flex; gap: 5px; align-items: center; }
  kbd { font: 600 10.5px/1 var(--mono); padding: 2px 5px; border-radius: 4px; border: 1px solid var(--hairline); background: var(--field); color: var(--muted); }
  .bar { display: flex; align-items: center; gap: 10px; flex: 1; flex-wrap: wrap; }
  .selinfo { display: inline-flex; align-items: center; gap: 10px; font-weight: 600; }
  .selinfo input { width: 16px; height: 16px; accent-color: var(--accent-strong); margin: 0; }
  .quiet { background: none; }
  .selacts { margin-left: auto; display: flex; gap: 6px; flex-wrap: wrap; }
  .fetching { display: inline-flex; align-items: center; gap: 8px; min-width: 0; margin-left: auto; }

  /* A narrow window gives the manager the whole window. */
  @media (max-width: 719px) {
    .favorites { width: 100vw; height: 100vh; border: 0; border-radius: 0; padding: 14px 14px 0; }
    .favorites :global(.toasts) { bottom: 112px; }
    footer { margin: 0 -14px; padding: 8px 14px; }
    .hint { display: none; }
    .selacts { margin-left: 0; width: 100%; justify-content: flex-end; }
    .sortlab { width: 100%; }
  }
</style>
