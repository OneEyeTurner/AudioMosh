<script lang="ts">
  import { tick } from "svelte";
  import { store } from "./store.svelte";
  import { updater } from "./updater.svelte";
  import { actionLabel, announcement, megabytes, percent } from "./update";
  import Icon from "./Icon.svelte";

  const phase = $derived(updater.state.phase);
  const inRoom = $derived(store.phase === "room");
  const pct = $derived(phase.kind === "downloading" ? percent(phase.received, phase.total) : null);
  let bar = $state<HTMLProgressElement>();

  // The buttons go away once the download starts, so move focus to the progress bar instead of
  // dropping it on the page.
  async function update() {
    const done = updater.install();
    await tick();
    bar?.focus();
    await done;
  }
</script>

<!-- Always in the page, so the screen reader hears each change. -->
<p class="sr-only" role="status">{announcement(phase, inRoom)}</p>

{#if phase.kind !== "none"}
  <section class="update" aria-label="App update" data-testid="update-banner" data-phase={phase.kind}>
    <Icon name="download" />
    {#if phase.kind === "ready"}
      <p class="text">
        <b>AudioMosh {phase.version} is ready</b>
        {#if phase.error}<span class="error" data-testid="update-error"><bdi>{phase.error}</bdi></span>{/if}
      </p>
      <div class="actions">
        <button class="btn btn-primary btn-sm" data-testid="update-now" onclick={update}>{actionLabel(inRoom)}</button>
        <button class="btn btn-sm" data-testid="update-later" onclick={() => updater.later()}>Later</button>
      </div>
    {:else if phase.kind === "downloading"}
      <p class="text">Downloading AudioMosh {phase.version}…</p>
      <div class="actions">
        {#if pct === null}
          <progress bind:this={bar} tabindex="-1" aria-label={`Downloading AudioMosh ${phase.version}`}></progress>
          <span class="num muted" aria-hidden="true">{megabytes(phase.received)}</span>
        {:else}
          <progress bind:this={bar} tabindex="-1" max="100" value={pct} aria-label={`Downloading AudioMosh ${phase.version}`}></progress>
          <span class="num muted pct" aria-hidden="true">{pct}%</span>
        {/if}
      </div>
    {:else}
      <p class="text"><span class="spinner" aria-hidden="true"></span>Installing AudioMosh {phase.version}. It restarts in a moment.</p>
    {/if}
  </section>
{/if}

<style>
  /* min-height keeps the bar as tall as its buttons once they give way to the progress bar. */
  .update {
    display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; min-height: 43px; padding: 7px 16px; font-size: 13px;
    background: var(--live-soft); border-bottom: 1px solid var(--accent);
  }
  .update > :global(svg) { flex: none; color: var(--accent-text); }
  .text { display: inline-flex; flex-wrap: wrap; align-items: center; gap: 4px 10px; min-width: 0; }
  .error { color: var(--red-text); overflow-wrap: anywhere; }
  .actions { display: inline-flex; align-items: center; gap: 8px; margin-left: auto; }
  .pct { min-width: 4ch; text-align: right; }
  .spinner { width: 12px; height: 12px; }
  progress {
    width: 160px; height: 6px; border: 0; border-radius: 999px; overflow: hidden;
    appearance: none; background: var(--surface-2);
  }
  progress::-webkit-progress-bar { background: var(--surface-2); border-radius: 999px; }
  progress::-webkit-progress-value { background: var(--live); border-radius: 999px; }
  progress:focus { outline: none; }
  progress:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
</style>
