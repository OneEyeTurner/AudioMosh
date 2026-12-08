<script lang="ts">
  import { store } from "./store.svelte";
  import Icon from "./Icon.svelte";
</script>

<div class="toasts" aria-live="polite" aria-atomic="false">
  {#each store.toasts as t (t.id)}
    <div class="toast card" class:error={t.kind === "error"} class:love={t.kind === "love"} class:spotlight={t.kind === "spotlight"} data-testid="toast" data-kind={t.kind} role={t.kind === "error" ? "alert" : "status"}>
      <Icon name={t.kind === "error" ? "warning" : t.kind === "love" ? "heart" : t.kind === "spotlight" ? "stage" : "check"} />
      <span class="text"><bdi>{t.text}</bdi></span>
      {#if t.action}
        {@const action = t.action}
        <button class="btn btn-sm btn-primary" data-testid="toast-action" aria-label={action.aria()} onclick={() => { action.run(); store.dismissToast(t.id); }}>{action.label}</button>
      {/if}
      <button class="icon-btn" aria-label="Dismiss" onclick={() => store.dismissToast(t.id)}><Icon name="close" size={14} /></button>
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed; right: 16px; bottom: 44px; z-index: 50;
    display: flex; flex-direction: column; gap: 8px; width: min(380px, calc(100vw - 32px));
  }
  .toast {
    display: flex; align-items: flex-start; gap: 10px; padding: 10px 8px 10px 12px;
    background: var(--surface-2); box-shadow: var(--shadow); animation: in 0.18s ease-out;
  }
  .toast.error { border-color: var(--red); }
  .toast.spotlight { align-items: center; border-color: var(--accent); }
  .toast.spotlight > :global(svg) { color: var(--accent); margin-top: 0; }
  .toast.spotlight .text { font-weight: 600; padding-top: 0; }
  .toast.error > :global(svg) { color: var(--red-text); }
  .toast.love > :global(svg) { color: var(--red-text); fill: currentColor; }
  .text { flex: 1; overflow-wrap: anywhere; padding-top: 1px; }
  @keyframes in { from { transform: translateY(8px); opacity: 0; } }
  .toast > :global(svg) { margin-top: 2px; flex: none; }
</style>
