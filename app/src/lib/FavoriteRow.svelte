<script lang="ts">
  import { coverHue, favoriteDate, libraryEntryFor, mainAction, marks, type FavoriteView } from "./favorites";
  import type { LibraryEntry } from "./library";
  import Icon from "./Icon.svelte";

  // One favorite in the manager's list. The list handles every click and key, by `data-key` and
  // `data-act`, so a row holds no handler and no control a screen reader must reach.
  let { f, pos, size, words, cover, active, selected, entries, inRoom }: {
    f: FavoriteView;
    /** Its place in the shown list, from 0. */
    pos: number;
    size: number;
    words: string[];
    cover: string | undefined;
    active: boolean;
    selected: boolean;
    entries: readonly LibraryEntry[];
    inRoom: boolean;
  } = $props();

  const main = $derived(mainAction(f, entries, inRoom).kind === "copy" ? "copy" : "queue");
  // Where the song came from. It shows in the lobby too, where nothing queues.
  const inLibrary = $derived(!f.link && libraryEntryFor(f, entries) !== null);
  const date = $derived(favoriteDate(f.atMs));
  const label = $derived(
    `${f.title}${f.artist ? `, ${f.artist}` : ""}${f.link ? `, from ${f.link.host}` : inLibrary ? ", in your library" : ""}${date ? `, ${date}` : ""}`,
  );
  const why = $derived(!inRoom ? "Join or host a room to queue songs" : "AudioMosh has no link or library file for this song");
</script>

{#snippet marked(text: string)}{#each marks(text, words) as s}{#if s.mark}<mark>{s.text}</mark>{:else}{s.text}{/if}{/each}{/snippet}

<div
  class="row"
  class:active
  role="option"
  id={`favorites-row-${pos}`}
  data-testid="favorites-row"
  data-key={f.key}
  aria-selected={selected}
  aria-setsize={size}
  aria-posinset={pos + 1}
  aria-label={label}
>
  <span class="check" data-act="check" aria-hidden="true"><Icon name="check" size={13} /></span>
  <span class="thumb" aria-hidden="true">
    {#if cover}
      <img src={cover} alt="" width="40" height="40" decoding="async" data-testid="favorite-cover" />
    {:else}
      <span class="ph" style:--h={coverHue(f.key)} data-testid="favorite-icon"><Icon name="file" size={22} /></span>
    {/if}
  </span>
  <span class="text" aria-hidden="true">
    <span class="t trunc" title={f.title}><bdi>{@render marked(f.title)}</bdi></span>
    <span class="a muted trunc">
      {#if f.artist}<bdi class="who">{@render marked(f.artist)}</bdi>{/if}
      {#if f.artist && (f.link || inLibrary)}<span class="sep">·</span>{/if}
      {#if f.link}<span class="src" title="From a link you queued"><Icon name="link" size={12} /><bdi>{f.link.host}</bdi></span>
      {:else if inLibrary}<span class="src" title="In your library"><Icon name="library" size={12} />Library</span>{/if}
    </span>
  </span>
  <span class="date muted num" aria-hidden="true">{date}</span>
  <span class="acts" aria-hidden="true">
    {#if main === "queue"}
      <button type="button" class="btn btn-sm btn-primary main" data-act="queue" tabindex="-1" title="Queue it (Enter)"><Icon name="queue" size={14} /><span class="word">Queue</span></button>
    {:else}
      <button type="button" class="btn btn-sm main" data-act="copy" tabindex="-1" title={`${why}. Copy "title by artist" (Enter)`}><Icon name="copy" size={14} /><span class="word">Copy</span></button>
    {/if}
    {#if f.link}<button type="button" class="icon-btn" data-act="open" tabindex="-1" title={`Open ${f.link.host} in your browser`}><Icon name="external" size={15} /></button>{/if}
    {#if main === "queue"}<button type="button" class="icon-btn" data-act="copy" tabindex="-1" title={`Copy "title by artist" (Ctrl+C)`}><Icon name="copy" size={15} /></button>{/if}
    <button type="button" class="icon-btn" data-act="remove" tabindex="-1" title="Remove (Delete)"><Icon name="trash" size={15} /></button>
  </span>
</div>

<style>
  .row {
    --thumb: 40px;
    position: relative; display: grid; grid-template-columns: 20px var(--thumb) minmax(0, 1fr) 150px; align-items: center; gap: 12px;
    height: var(--rowh); padding: 0 6px 0 8px; border-radius: 10px; cursor: default; user-select: none;
  }
  .row:hover, .row.active { background: var(--row); }
  :global(.list.kb) .row.active { box-shadow: inset 0 0 0 2px var(--focus); }
  .row[aria-selected="true"] { background: color-mix(in srgb, var(--accent) 17%, transparent); }
  .row[aria-selected="true"].active { background: color-mix(in srgb, var(--accent) 24%, transparent); }
  .check { width: 18px; height: 18px; border-radius: 5px; border: 1.5px solid var(--muted); display: grid; place-items: center; opacity: 0; transition: opacity 0.12s; cursor: pointer; color: transparent; }
  .check :global(svg) { stroke-width: 3; }
  .row:hover .check, .row.active .check, :global(.list.selecting) .check { opacity: 1; }
  .row[aria-selected="true"] .check { background: var(--accent-strong); border-color: var(--accent-strong); color: #fff; opacity: 1; }
  :global(:root[data-motion="reduce"]) .check { transition: none; }
  .thumb { width: var(--thumb); height: var(--thumb); border-radius: 7px; overflow: hidden; background: var(--row); position: relative; display: block; }
  .thumb img { width: 100%; height: 100%; display: block; object-fit: cover; }
  /* A favorite with no cover: a note on a tile tinted by its key, so the same song keeps its color. */
  .ph {
    position: absolute; inset: 0; display: grid; place-items: center;
    --a: hsl(var(--h) 42% 30%); --b: hsl(calc(var(--h) + 38) 46% 19%); --ink: hsl(var(--h) 85% 84%);
    background: linear-gradient(135deg, var(--a), var(--b)); color: var(--ink);
  }
  :global(:root[data-theme="light"]) .ph { --a: hsl(var(--h) 70% 90%); --b: hsl(calc(var(--h) + 38) 60% 80%); --ink: hsl(var(--h) 55% 32%); }
  .text { display: flex; flex-direction: column; min-width: 0; gap: 1px; }
  .t { font-weight: 600; }
  .a { font-size: 12.5px; display: flex; align-items: center; gap: 6px; }
  .a > * { flex: none; }
  .a > .who { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .src { display: inline-flex; align-items: center; gap: 3px; }
  .sep { opacity: 0.6; }
  mark { background: color-mix(in srgb, var(--accent) 38%, transparent); color: inherit; border-radius: 3px; padding: 0 1px; margin: 0 -1px; }
  .date { font-size: 12px; text-align: right; padding-right: 6px; }
  .acts { display: none; justify-content: flex-end; align-items: center; gap: 2px; }
  .row:hover .acts, .row.active .acts { display: flex; }
  .row:hover .date, .row.active .date { display: none; }

  /* A narrow window keeps one action and Remove. The selection bar has the rest. */
  @media (max-width: 719px) {
    .row { grid-template-columns: 20px var(--thumb) minmax(0, 1fr) auto; gap: 10px; }
    .acts .main { width: 30px; min-height: 30px; padding: 0; }
    .acts .main .word, .acts [data-act="open"], .acts .icon-btn[data-act="copy"] { display: none; }
  }
</style>
