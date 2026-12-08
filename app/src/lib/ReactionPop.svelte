<script lang="ts">
  // One reaction over an alien. An emoji floats up and fades. The tractor beam hangs a saucer
  // over the alien and lifts it in the beam; the flyby sends a saucer across the row. With
  // reduced motion each holds still for its time instead.
  import { reactionInfo, type Pop } from "./bubbles";

  let { pop, index = 0 }: { pop: Pop; index?: number } = $props();

  const info = $derived(reactionInfo(pop.reaction));
</script>

{#if pop.reaction === "tractorBeam"}
  <span class="scene beam" data-testid={`pop-${pop.from}`} data-reaction={pop.reaction} data-id={pop.id} aria-hidden="true">
    <svg viewBox="0 0 48 60" width="48" height="60">
      <polygon class="ray" points="17,14 31,14 44,58 4,58" />
      <ellipse class="dome" cx="24" cy="8" rx="8" ry="6" />
      <ellipse class="hull" cx="24" cy="12" rx="17" ry="5" />
      <circle class="light" cx="14" cy="12.5" r="1.4" />
      <circle class="light" cx="24" cy="14" r="1.4" />
      <circle class="light" cx="34" cy="12.5" r="1.4" />
    </svg>
  </span>
{:else if pop.reaction === "flyby"}
  <span class="scene flyby" data-testid={`pop-${pop.from}`} data-reaction={pop.reaction} data-id={pop.id} aria-hidden="true">
    <svg viewBox="0 0 48 20" width="40" height="17">
      <ellipse class="dome" cx="24" cy="7" rx="8" ry="6" />
      <ellipse class="hull" cx="24" cy="11" rx="20" ry="5.5" />
      <circle class="light" cx="12" cy="11.5" r="1.4" />
      <circle class="light" cx="24" cy="13" r="1.4" />
      <circle class="light" cx="36" cy="11.5" r="1.4" />
    </svg>
  </span>
{:else}
  <span class="emoji" style:--i={index} data-testid={`pop-${pop.from}`} data-reaction={pop.reaction} data-id={pop.id} aria-hidden="true">{info.emoji}</span>
{/if}

<style>
  /* Above the alien's head, left of where its bubble starts; a second and third sit further left. */
  .emoji {
    position: absolute; z-index: 4; pointer-events: none;
    left: calc(50% - 8px - var(--i) * 17px); top: -10px;
    font-size: 16px; line-height: 1;
    animation: float 2.6s ease-out forwards;
  }
  @keyframes float {
    0% { opacity: 0; transform: translateY(6px) scale(0.6); }
    15% { opacity: 1; transform: translateY(0) scale(1.15); }
    75% { opacity: 1; }
    100% { opacity: 0; transform: translateY(-22px) scale(1); }
  }

  .scene { position: absolute; z-index: 4; pointer-events: none; }
  .hull { fill: #94a3b8; stroke: #1e1433; stroke-width: 1.2; }
  .dome { fill: #a5f3fc; stroke: #1e1433; stroke-width: 1.2; }
  .light { fill: #fde047; }

  /* The saucer hangs over the alien's head, its beam over the alien. */
  .beam { left: 50%; bottom: 0; margin-left: -24px; animation: hover 2.6s ease-in-out forwards; }
  .ray { fill: #fde047; opacity: 0.45; animation: ray 2.6s ease-in-out forwards; }
  .beam .light { animation: blink 0.4s steps(2) infinite; }
  @keyframes hover {
    0% { opacity: 0; transform: translateY(-14px); }
    15%, 85% { opacity: 1; transform: translateY(0); }
    100% { opacity: 0; transform: translateY(-14px); }
  }
  @keyframes ray { 0%, 12% { opacity: 0; } 25%, 80% { opacity: 0.45; } 100% { opacity: 0; } }
  @keyframes blink { 50% { opacity: 0.3; } }

  /* The saucer zips from left to right across the member's row, with a little dip. */
  .flyby { left: -36px; top: -14px; animation: zip 2.2s cubic-bezier(0.45, 0.05, 0.4, 1) forwards; }
  @keyframes zip {
    0% { opacity: 0; transform: translate(0, 0) rotate(-8deg); }
    12% { opacity: 1; }
    50% { transform: translate(130px, 10px) rotate(6deg); }
    88% { opacity: 1; }
    100% { opacity: 0; transform: translate(260px, -6px) rotate(-6deg); }
  }

  /* Still: the emoji sits by the alien, the beam stays lit, the saucer waits at the alien's side. */
  :global(:root[data-motion="reduce"]) .emoji,
  :global(:root[data-motion="reduce"]) .scene,
  :global(:root[data-motion="reduce"]) .scene * { animation: none !important; }
  :global(:root[data-motion="reduce"]) .flyby { left: -4px; top: -20px; }
</style>
