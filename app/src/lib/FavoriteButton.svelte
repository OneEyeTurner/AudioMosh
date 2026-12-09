<script lang="ts">
  import { store } from "./store.svelte";
  import { heart } from "./favorites";
  import type { StageSong } from "./favorites";

  // The heart on a seat. A favorite stays on this machine. `heart` decides whether it shows and
  // whether it is full, from the seat's song and the saved favorites. It is never disabled while a
  // save runs, which would drop the keyboard focus: the store ignores the click. `StageCard` tells
  // the room which song I love.
  let { song, testid = "stage-favorite" }: { song: StageSong | null; testid?: string } = $props();
  const h = $derived(heart(store.favorites, song));
</script>

{#if h.show}
  <button
    type="button"
    class="icon-btn fav"
    data-testid={testid}
    data-state={h.on ? "on" : "off"}
    aria-pressed={h.on}
    aria-label={h.label}
    title={h.tip}
    aria-busy={store.favoriteBusy}
    onclick={() => song && void store.toggleFavorite(song)}
  >
    <svg width="20" height="20" viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path
        d="M12 20.3l-1.3-1.2C5.6 14.5 2.5 11.6 2.5 8a4.9 4.9 0 0 1 5-5c1.7 0 3.4.8 4.5 2.1A6 6 0 0 1 16.5 3a4.9 4.9 0 0 1 5 5c0 3.6-3.1 6.5-8.2 11.1z"
        fill={h.on ? "currentColor" : "none"}
        stroke="currentColor"
        stroke-width="2"
        stroke-linejoin="round"
      />
    </svg>
  </button>
{/if}

<style>
  /* A tile and a compact row set a smaller heart with `--fav-size` and `--fav-icon`. */
  .fav { width: var(--fav-size, 36px); height: var(--fav-size, 36px); flex: none; }
  .fav svg { width: var(--fav-icon, 20px); height: var(--fav-icon, 20px); }
  .fav[aria-pressed="true"] { color: var(--red-text); background: transparent; border-color: transparent; }
  .fav[aria-pressed="true"]:hover { color: var(--red-text); }
  .fav[aria-pressed="true"] svg { animation: pop 0.25s ease-out; }
  @keyframes pop { from { transform: scale(0.7); } 60% { transform: scale(1.15); } }
  :global(:root[data-motion="reduce"]) .fav svg { animation: none; }
</style>
