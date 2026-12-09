<script lang="ts">
  import { reactionInfo, type Pop } from "./bubbles";

  let { pop }: { pop: Pop } = $props();

  const info = $derived(reactionInfo(pop.reaction));
</script>

<span class="pop" data-testid={`pop-${pop.from}`} data-reaction={pop.reaction} data-id={pop.id} aria-hidden="true"><i>{info.emoji}</i></span>

<style>
  .pop { display: block; font-size: 15px; line-height: 1; pointer-events: none; }
  .pop i {
    display: block; padding: 3px; font-style: normal; background: var(--surface); border: 1px solid var(--border);
    border-radius: 999px; animation: badge 2.6s ease-out forwards;
  }
  @keyframes badge {
    0% { opacity: 0; transform: scale(0.3); }
    10% { opacity: 1; transform: scale(1.25); }
    18% { transform: scale(1); }
    85% { opacity: 1; }
    100% { opacity: 0; }
  }
  :global(:root[data-motion="reduce"]) .pop i { animation: none; }
</style>
