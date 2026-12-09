<script lang="ts">
  import { PICKER_ORDER, hostCantShow, reactionInfo, type ReactionName } from "./bubbles";

  // `hostSpeaks` is `RoomView.hostSpeaks`: a reaction newer than the host's protocol stays in its
  // place, dimmed, and says why. Picking it shows the reason and uses up nothing.
  let { id, hostSpeaks, onpick, onclose }: { id: string; hostSpeaks: number; onpick: (r: ReactionName) => void; onclose: () => void } = $props();

  const COLS = 5;
  let at = $state(0);
  let buttons: HTMLButtonElement[] = $state([]);

  $effect(() => {
    buttons[0]?.focus();
  });

  function key(e: KeyboardEvent) {
    const last = PICKER_ORDER.length - 1;
    const to = {
      ArrowRight: Math.min(last, at + 1),
      ArrowLeft: Math.max(0, at - 1),
      ArrowDown: Math.min(last, at + COLS),
      ArrowUp: Math.max(0, at - COLS),
      Home: 0,
      End: last,
    }[e.key];
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onclose();
    } else if (to !== undefined) {
      e.preventDefault();
      at = to;
      buttons[at]?.focus();
    }
  }
</script>

<div {id} class="picker" role="toolbar" aria-label="Reactions" data-testid="reaction-picker" data-keepout tabindex="-1" onkeydown={key}>
  {#each PICKER_ORDER as name, i (name)}
    {@const r = reactionInfo(name)}
    {@const cant = hostCantShow(name, hostSpeaks)}
    <button
      type="button"
      class="react"
      class:scene={r.scene}
      class:off={!!cant}
      bind:this={buttons[i]}
      tabindex={i === at ? 0 : -1}
      aria-label={r.label}
      aria-disabled={cant ? "true" : undefined}
      aria-describedby={cant ? `${id}-${r.name}-why` : undefined}
      title={cant ?? r.label}
      data-testid={`react-${r.name}`}
      onfocus={() => (at = i)}
      onclick={() => onpick(r.name)}
    >
      <span aria-hidden="true">{r.emoji}</span>
      {#if r.name === "tractorBeam"}<i class="beam" aria-hidden="true"></i>{/if}
      {#if r.name === "flyby"}<i class="trail" aria-hidden="true"></i>{/if}
      {#if cant}<span id={`${id}-${r.name}-why`} class="sr-only">{cant}</span>{/if}
    </button>
  {/each}
</div>

<style>
  .picker {
    position: absolute; z-index: 40; right: 0; bottom: calc(100% + 6px);
    display: grid; grid-template-columns: repeat(5, 34px); gap: 4px; padding: 6px;
    background: var(--surface); border: 1px solid var(--border); border-radius: var(--radius-sm);
    box-shadow: var(--shadow);
  }
  .react {
    position: relative; width: 34px; height: 34px; display: grid; place-items: center;
    font-size: 18px; line-height: 1; border: 1px solid transparent; border-radius: 8px; background: transparent;
  }
  .react:hover { background: var(--surface-2); border-color: var(--border); }
  .react.off { opacity: 0.35; cursor: not-allowed; }
  .react.off:hover { background: transparent; border-color: transparent; }
  /* The two scenes get a mark of their own: a beam under the saucer, a trail behind it. */
  .beam { position: absolute; left: 50%; bottom: 2px; width: 12px; height: 9px; margin-left: -6px; background: #fde047; opacity: 0.6; clip-path: polygon(30% 0, 70% 0, 100% 100%, 0 100%); }
  .trail { position: absolute; left: 3px; top: 50%; width: 9px; height: 2px; border-radius: 1px; background: var(--accent-text); box-shadow: 0 -4px 0 var(--accent-text), 0 4px 0 var(--accent-text); opacity: 0.8; }
</style>
