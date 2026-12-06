<script lang="ts">
  import { store } from "./store.svelte";
  import Icon from "./Icon.svelte";
  import ShareSheet from "./ShareSheet.svelte";

  let sheet = $state(false);
  const ordered = $derived([...store.shares].sort((a, b) => Number(b.state === "live") - Number(a.state === "live") || a.id - b.id));
</script>

<section class="card audio">
  <div class="top">
    <h2 class="card-title">Your audio</h2>
    <button class="btn btn-primary btn-sm" data-testid="share-button" onclick={() => (sheet = true)}><Icon name="upload" size={14} />Share</button>
  </div>
  {#if ordered.length}
    <ul class="shares">
      {#each ordered as s (s.id)}
        <li class="share" data-testid={`my-share-${s.id}`} data-state={s.state}>
          <span class="kind"><Icon name={s.kind} /></span>
          <div class="info">
            <span class="label trunc"><bdi>{s.label}</bdi></span>
            {#if s.state === "live"}
              <span class="state live"><i class="dot live"></i>Live</span>
            {:else}
              <span class="state muted"><i class="dot"></i>Stopped: {s.reason || "ended"}</span>
            {/if}
          </div>
          {#if s.state === "live"}
            <button class="btn btn-sm btn-danger" data-testid={`stop-share-${s.id}`} aria-label={`Stop sharing ${s.label}`} onclick={() => void store.stopShare(s.id)}><Icon name="stop" size={12} />Stop</button>
          {/if}
        </li>
      {/each}
    </ul>
  {:else}
    <p class="muted">You are not sharing anything. Share an app, your system audio or an input device.</p>
  {/if}
</section>

{#if sheet}<ShareSheet onclose={() => (sheet = false)} />{/if}

<style>
  .audio { padding: 14px; display: flex; flex-direction: column; gap: 10px; }
  .top { display: flex; align-items: center; justify-content: space-between; }
  .shares { display: flex; flex-direction: column; gap: 6px; }
  .share { display: flex; align-items: center; gap: 10px; padding: 8px 10px; border-radius: var(--radius-sm); background: var(--surface-2); }
  .share[data-state="live"] { background: var(--live-soft); }
  .kind { color: var(--muted); flex: none; display: inline-grid; }
  .info { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .label { font-weight: 600; }
  .state { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; overflow-wrap: anywhere; }
  .state.live { color: var(--green-text); }
</style>
