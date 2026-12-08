<script lang="ts">
  import { tick } from "svelte";
  import * as api from "./api";
  import { store } from "./store.svelte";
  import { updater } from "./updater.svelte";
  import { MOVED, showMoveNotice } from "./update";
  import Icon from "./Icon.svelte";

  // Shown once, in AudioMosh Dev only. Settings, Updates keeps saying it after this closes.
  let seen = $state(localStorage.getItem(MOVED.seenKey));
  const show = $derived(showMoveNotice(updater.moved, seen));

  async function releases() {
    try {
      await api.openPage("latest");
    } catch (e) {
      store.toast(e instanceof Error ? e.message : String(e));
    }
  }

  // The notice goes away, so focus moves on to the first control of the lobby or the room.
  async function close() {
    localStorage.setItem(MOVED.seenKey, "1");
    seen = "1";
    await tick();
    document.querySelector<HTMLElement>("#main-view :is(button, input, select, textarea, a[href]):not(:disabled)")?.focus();
  }
</script>

{#if show}
  <section class="moved" aria-label="AudioMosh Dev has moved" data-testid="move-notice">
    <Icon name="download" />
    <div class="text">
      <p><b>{MOVED.title}</b> {MOVED.steps}</p>
      <p class="muted">{MOVED.stays}</p>
    </div>
    <div class="actions">
      <button type="button" class="btn btn-primary btn-sm" data-testid="move-releases" onclick={() => void releases()}>
        <Icon name="external" size={14} />Open Releases
      </button>
      <button type="button" class="btn btn-sm" data-testid="move-close" onclick={() => void close()}>Got it</button>
    </div>
  </section>
{/if}

<style>
  .moved {
    display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; padding: 8px 16px; font-size: 13px;
    background: var(--live-soft); border-bottom: 1px solid var(--accent);
  }
  .moved > :global(svg) { flex: none; color: var(--accent-text); }
  .text { display: flex; flex-direction: column; gap: 2px; flex: 1 1 320px; min-width: 0; }
  .actions { display: inline-flex; align-items: center; gap: 8px; margin-left: auto; }
</style>
