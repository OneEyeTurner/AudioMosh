<script lang="ts">
  // The listbox under the link box's input. The input keeps focus and names the active option
  // with `aria-activedescendant`, so nothing here takes focus. A thumbnail is only ever the
  // `data:` URL the backend returned.
  import { lengthText, type ShownHit } from "./search";

  interface Props {
    hits: ShownHit[];
    active: number;
    onpick: (hit: ShownHit) => void;
  }
  let { hits, active, onpick }: Props = $props();
</script>

<!-- A mousedown on the list must not take focus from the input. Keys are the input's. -->
<ul id="queue-link-results" class="results" role="listbox" aria-label="YouTube results" data-testid="queue-search-results" onmousedown={(e) => e.preventDefault()}>
  {#each hits as hit, i (hit.id)}
    {@const length = lengthText(hit)}
    <!-- svelte-ignore a11y_click_events_have_key_events -->
    <li
      id="queue-search-option-{i}"
      class="opt"
      class:live={hit.live}
      role="option"
      data-testid="queue-search-option-{i}"
      aria-selected={i === active}
      aria-disabled={hit.live ? "true" : undefined}
      onclick={() => onpick(hit)}
    >
      <span class="thumb">{#if hit.thumb}<img src={hit.thumb} alt="" width="64" height="36" />{/if}</span>
      <span class="text">
        <span class="title trunc"><bdi>{hit.title}</bdi></span>
        <span class="meta muted trunc">
          {#if hit.channel}<bdi>{hit.channel}</bdi>{/if}{#if hit.channel && length}<span aria-hidden="true">{" · "}</span>{/if}{#if length}<span class="num">{length}</span>{/if}
        </span>
      </span>
    </li>
  {/each}
</ul>

<style>
  .results {
    display: flex; flex-direction: column; gap: 2px; padding: 4px;
    border: 1px solid var(--border); border-radius: var(--radius-sm); background: var(--surface-2);
  }
  .opt {
    display: grid; grid-template-columns: 64px minmax(0, 1fr); align-items: center; gap: 10px;
    padding: 4px; border-radius: 8px; cursor: pointer; min-width: 0;
  }
  .opt:hover, .opt[aria-selected="true"] { background: var(--row); }
  .opt[aria-selected="true"] { outline: 2px solid var(--focus); outline-offset: -2px; }
  .opt.live { cursor: not-allowed; }
  .opt.live .thumb, .opt.live .text { opacity: 0.55; }
  .thumb {
    display: block; width: 64px; height: 36px; border-radius: 4px; overflow: hidden;
    background: var(--field);
  }
  .thumb img { display: block; width: 64px; height: 36px; object-fit: cover; }
  .text { display: flex; flex-direction: column; gap: 1px; min-width: 0; }
  .title { font-size: 13px; color: var(--text); }
  .meta { font-size: 12px; }
</style>
