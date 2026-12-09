<script lang="ts">
  import { library } from "./library.svelte";
  import { keepTip } from "./library";
  import Icon from "./Icon.svelte";

  // A toggle whose name stays the same: Kept is `aria-pressed`, Saving `aria-busy`, and a failure
  // is the description, the line `errorId` names. Never `disabled`, which would drop the keyboard
  // focus: Kept is `aria-disabled` too, and a press on it does nothing.
  let { entry, title, keepKey, testid, errorId }: { entry: number; title: string; keepKey: string | null; testid: string; errorId: string } = $props();

  const k = $derived(library.keepFor(entry, keepKey));
</script>

{#if k}
  <button
    type="button"
    class="icon-btn keep"
    data-testid={testid}
    data-state={k.kind}
    aria-label={`Keep ${title} in your library`}
    title={keepTip(k)}
    aria-pressed={k.kind === "kept"}
    aria-disabled={k.kind === "kept"}
    aria-describedby={k.kind === "failed" ? errorId : undefined}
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
