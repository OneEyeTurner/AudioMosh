<script lang="ts">
  import { tick } from "svelte";
  import { store } from "./store.svelte";
  import { favoriteDate } from "./favorites";
  import Icon from "./Icon.svelte";

  let list = $state<HTMLUListElement>();
  let empty = $state<HTMLParagraphElement>();

  // The remove button goes with its row, so focus moves to the row that takes its place, or the
  // one before, or the empty note.
  async function remove(key: string, at: number) {
    if (!(await store.removeFavorite(key))) return;
    await tick();
    const buttons = list?.querySelectorAll<HTMLButtonElement>("button") ?? [];
    const next = buttons[Math.min(at, buttons.length - 1)];
    if (next) next.focus();
    else empty?.focus();
  }
</script>

{#if store.favorites.length === 0}
  <p class="muted" data-testid="favorites-empty" tabindex="-1" bind:this={empty}>
    Songs you heart on the stage show here. They stay on this computer.
  </p>
{:else}
  <p class="muted" data-testid="favorites-count">
    {store.favorites.length === 1 ? "1 song" : `${store.favorites.length} songs`} on this computer.
  </p>
  <ul class="list" data-testid="favorites-list" bind:this={list}>
    {#each store.favorites as f, i (f.key)}
      <li class="row" data-testid="favorite">
        <div class="what">
          <span class="title trunc" title={f.title}><bdi>{f.title}</bdi></span>
          <span class="meta muted trunc">
            {#if f.artist}<bdi>{f.artist}</bdi>{" · "}{/if}{#if f.link}<bdi>{f.link.host}</bdi>{" · "}{/if}{favoriteDate(f.atMs)}
          </span>
        </div>
        <button type="button" class="icon-btn" aria-label={`Remove ${f.title} from favorites`} title="Remove from favorites" onclick={() => void remove(f.key, i)}>
          <Icon name="trash" size={14} />
        </button>
      </li>
    {/each}
  </ul>
{/if}

<style>
  .list { list-style: none; margin: 0; padding: 0; max-height: 240px; overflow: auto; display: flex; flex-direction: column; gap: 2px; }
  .row { display: flex; align-items: center; gap: 8px; padding: 4px 0; }
  .what { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .title { font-weight: 600; }
  .meta { font-size: 12px; }
</style>
