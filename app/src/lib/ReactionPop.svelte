<script lang="ts">
  // The badge of a reaction its sender's saucer acts out: the emoji, small, by the dome, for the
  // 2.6 s the alien and its saucer take to act it. The motion is the reaction (`reactions.ts`); the
  // badge says which one it is. The tractor beam and the flyby have none: they are the saucer's own
  // beam and speed trail. The sky places it and hides it from screen readers, who hear the
  // reaction in the live region.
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
  /* Still: the badge sits by the saucer for its time. */
  :global(:root[data-motion="reduce"]) .pop i { animation: none; }
</style>
