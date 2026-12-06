<script lang="ts">
  import { store } from "./store.svelte";
  import { QUEUE_SOURCE, findMember } from "./util";
  import Icon from "./Icon.svelte";

  const v = $derived(store.view!);
  const owner = $derived(v.stage ? findMember(v, v.stage.member) : undefined);
  const source = $derived(owner?.sources.find((s) => s.id === v.stage?.source));
  const playing = $derived(store.stagePlaying);
  const mineOnStage = $derived(v.stage?.member === v.me);
  const away = $derived(store.listen.kind === "solo");
</script>

<section class="card stage" data-testid="stage-card" data-state={playing ? "playing" : "idle"}>
  <h2 class="card-title">Stage</h2>
  <div class="row">
    <div class="eq" class:on={playing} aria-hidden="true">
      <i></i><i></i><i></i><i></i><i></i><i></i><i></i>
    </div>
    <div class="who">
      {#if owner && source}
        <p class="owner" data-testid="stage-owner"><bdi>{owner.name}</bdi></p>
        <p class="label muted" data-testid="stage-label"><Icon name={source.kind} size={14} /><span class="trunc"><bdi>{source.label}</bdi></span></p>
      {:else}
        <p class="owner idle-text">Nothing on stage</p>
        <p class="label muted">Share some audio, or take the stage from a member's source.</p>
      {/if}
    </div>
    <span class="state num" class:live={playing}>
      {#if playing}<i class="dot live"></i>Live{:else}Idle{/if}
    </span>
  </div>
  {#if mineOnStage && v.stage?.source === QUEUE_SOURCE && !away}<p class="hint muted">Your queued track is on stage. You hear it with the same short delay as the rest of the room.</p>
  {:else if mineOnStage && v.stage?.source !== QUEUE_SOURCE}<p class="hint muted">You are on stage. Your audio is not played back to you.</p>
  {:else if away && owner}<p class="hint muted">You are listening to something else. Switch to Stage to hear this.</p>{/if}
</section>

<style>
  .stage { padding: 16px 18px; display: flex; flex-direction: column; gap: 12px; background: var(--surface); }
  .stage[data-state="playing"] { border-color: var(--accent); background: linear-gradient(var(--surface), var(--surface)) padding-box, var(--live) border-box; border: 1px solid transparent; }
  .row { display: flex; align-items: center; gap: 18px; }
  .who { flex: 1; min-width: 0; }
  .owner { font-size: 22px; font-weight: 700; letter-spacing: -0.01em; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .idle-text { color: var(--muted); }
  .label { display: flex; align-items: center; gap: 6px; margin-top: 2px; }
  .state { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; font-weight: 600; color: var(--muted); }
  .state.live { color: var(--green-text); }
  .hint { font-size: 13px; }

  .eq { display: flex; align-items: flex-end; gap: 4px; height: 56px; width: 76px; flex: none; }
  .eq i { flex: 1; height: 12%; border-radius: 3px; background: var(--border); transform-origin: bottom; }
  .eq.on i { background: var(--live); height: 100%; animation: bounce 0.9s ease-in-out infinite alternate; }
  .eq.on i:nth-child(1) { animation-duration: 0.7s; }
  .eq.on i:nth-child(2) { animation-duration: 1.1s; animation-delay: -0.3s; }
  .eq.on i:nth-child(3) { animation-duration: 0.8s; animation-delay: -0.5s; }
  .eq.on i:nth-child(4) { animation-duration: 1.3s; animation-delay: -0.1s; }
  .eq.on i:nth-child(5) { animation-duration: 0.9s; animation-delay: -0.6s; }
  .eq.on i:nth-child(6) { animation-duration: 1.2s; animation-delay: -0.2s; }
  .eq.on i:nth-child(7) { animation-duration: 0.75s; animation-delay: -0.4s; }
  @keyframes bounce { from { transform: scaleY(0.15); } to { transform: scaleY(1); } }
  @media (prefers-reduced-motion: reduce) { .eq.on i { transform: scaleY(0.7); } }
</style>
