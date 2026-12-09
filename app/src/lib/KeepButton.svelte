<script lang="ts">
  import { library } from "./library.svelte";
  import { keepOf, keepWords } from "./library";
  import Icon from "./Icon.svelte";

  // Keeps the song of a queue entry in the library. `keepKey` is null for a song with no link,
  // which gets no button. The button is never `disabled`, which would drop the keyboard focus:
  // Kept says so with `aria-disabled`, Saving with `aria-busy`, and a press on Kept does nothing.
  let { entry, title, keepKey, testid }: { entry: number; title: string; keepKey: string | null; testid: string } = $props();

  const k = $derived(keepOf(keepKey, library.view, !!library.keeping[entry], library.keepFailed[entry] ?? null));
  const words = $derived(k && keepWords(k, title));
</script>

{#if k && words}
  <button
    type="button"
    class="icon-btn keep"
    data-testid={testid}
    data-state={k.kind}
    aria-label={words.label}
    title={words.tip}
    aria-disabled={k.kind === "kept"}
    aria-busy={k.kind === "saving"}
    onclick={() => { if (k.kind !== "kept") void library.keep(entry, title); }}
  >
    {#if k.kind === "saving"}<span class="spinner" aria-hidden="true"></span>
    {:else if k.kind === "failed"}<Icon name="warning" />
    {:else}<Icon name="bookmark" filled={k.kind === "kept"} />{/if}
  </button>
{/if}

<style>
  .keep[data-state="kept"] { color: var(--accent-text); opacity: 1; cursor: default; }
  .keep[data-state="failed"] { color: var(--red-text); }
  .keep[data-state="saving"] { color: var(--text); }
</style>
