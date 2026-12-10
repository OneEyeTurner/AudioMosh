<script lang="ts">
  import { store } from "./store.svelte";
  import Icon from "./Icon.svelte";

  // A toast that closes with the focus in it would drop the focus to the page. Svelte detaches it
  // before any teardown runs, so hand the focus on before the page changes: the spotlight and join toasts to
  // the stage heading, any other to the next toast that stays, else the stage heading, else the
  // first control of the page, or of the dialog the toast sits in (Settings), which holds the focus.
  // Moving it first also gives a sheet that Take the stage opens a place to return focus to. Only
  // keyboard focus scrolls there: a click also focuses the button, and must not move the room.
  $effect.pre(() => {
    const stay = new Set(store.toasts.map((t) => t.id));
    const held = document.activeElement;
    const from = held?.closest<HTMLElement>("[data-toast-id]");
    if (!held || !from || stay.has(Number(from.dataset.toastId))) return;
    const dialog = from.closest("dialog");
    const stage = dialog ? null : document.getElementById("stage-title");
    const next = [...document.querySelectorAll<HTMLElement>("[data-toast-id]")]
      .find((el) => stay.has(Number(el.dataset.toastId)))
      ?.querySelector<HTMLElement>("[data-testid='toast-dismiss']");
    const first = [...(dialog ?? document.getElementById("main-view"))?.querySelectorAll<HTMLElement>(":is(button, input, select, textarea, a[href]):not(:disabled)") ?? []]
      .find((el) => !el.closest("[data-toast-id]"));
    const to = (from.dataset.kind === "spotlight" || from.dataset.kind === "join" ? stage : null) ?? next ?? stage ?? first;
    to?.focus({ preventScroll: !held.matches(":focus-visible") });
  });
</script>

<div class="toasts" aria-live="polite" aria-atomic="false">
  {#each store.toasts as t (t.id)}
    <div class="toast card" class:error={t.kind === "error"} class:love={t.kind === "love"} class:spotlight={t.kind === "spotlight" || t.kind === "join"} data-testid="toast" data-kind={t.kind} data-toast-id={t.id} role={t.kind === "error" ? "alert" : "status"}>
      {#if t.thumb}<img class="thumb" src={t.thumb} alt="" width="32" height="32" data-testid="toast-thumb" />
      {:else}<Icon name={t.kind === "error" ? "warning" : t.kind === "love" ? "heart" : t.kind === "spotlight" ? "stage" : t.kind === "join" ? "users" : "check"} />{/if}
      <span class="text"><bdi>{t.text}</bdi></span>
      {#if t.action}
        {@const action = t.action}
        <button class="btn btn-sm btn-primary" data-testid="toast-action" aria-label={action.aria()} onclick={() => { action.run(); store.dismissToast(t.id); }}>{action.label}</button>
      {/if}
      <button class="icon-btn" data-testid="toast-dismiss" aria-label="Dismiss" onclick={() => store.dismissToast(t.id)}><Icon name="close" size={14} /></button>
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
  .toast[data-kind="join"] .text { font-weight: 500; }
  .toast.error > :global(svg) { color: var(--red-text); }
  .toast.love > :global(svg) { color: var(--red-text); fill: currentColor; }
  .text { flex: 1; overflow-wrap: anywhere; padding-top: 1px; }
  @keyframes in { from { transform: translateY(8px); opacity: 0; } }
  .toast > :global(svg) { margin-top: 2px; flex: none; }
  .thumb { width: 32px; height: 32px; border-radius: 6px; flex: none; display: block; object-fit: cover; margin: -6px 0; }
</style>
