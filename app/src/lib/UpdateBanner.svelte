<script lang="ts">
  import { tick } from "svelte";
  import { store } from "./store.svelte";
  import { updater } from "./updater.svelte";
  import { actionLabel, announcement, megabytes, percent, visible } from "./update";
  import Icon from "./Icon.svelte";

  const phase = $derived(updater.state.phase);
  // Entering a room counts: a restart would cut the join short.
  const inRoom = $derived(store.phase !== "lobby");
  const pct = $derived(phase.kind === "downloading" ? percent(phase.received, phase.total) : null);
  let bar = $state<HTMLProgressElement>();
  let now = $state<HTMLButtonElement>();
  let box = $state<HTMLElement>();

  // Each step removes the control that has focus, so put focus where the user can carry on
  // instead of dropping it on the page: the progress bar during the download, the banner while a
  // downloaded update installs, the button again when the banner asks again.
  async function update() {
    const done = updater.install();
    await tick();
    (bar ?? box)?.focus();
    await done;
    await tick();
    if (!document.activeElement || document.activeElement === document.body) now?.focus();
  }

  // The banner goes away, so focus moves on to the first control of the lobby or the room.
  async function later() {
    updater.later();
    await tick();
    document.querySelector<HTMLElement>("#main-view :is(button, input, select, textarea, a[href]):not(:disabled)")?.focus();
  }
</script>

<!-- Always in the page, so the screen reader hears each change. -->
<p class="sr-only" role="status">{announcement(phase, inRoom, updater.name)}</p>

{#if visible(phase)}
  <section class="update" aria-label="App update" data-testid="update-banner" data-phase={phase.kind} tabindex="-1" bind:this={box}>
    <Icon name="download" />
    {#if phase.kind === "ready"}
      <p class="text">
        <b>{updater.name} {phase.version} is ready</b>
        {#if phase.error}<span class="error" data-testid="update-error"><bdi>{phase.error}</bdi></span>{/if}
      </p>
      <div class="actions">
        <button class="btn btn-primary btn-sm" data-testid="update-now" bind:this={now} onclick={update}>{actionLabel(inRoom)}</button>
        <button class="btn btn-sm" data-testid="update-later" onclick={later}>Later</button>
      </div>
    {:else if phase.kind === "downloading"}
      <p class="text">Downloading {updater.name} {phase.version}…</p>
      <div class="actions">
        <!-- One element for both, so focus stays on it once the size is known. Without a value it
             shows that the size is unknown. -->
        <progress bind:this={bar} tabindex="-1" max="100" value={pct} aria-label="Download progress"></progress>
        {#if pct === null}
          <span class="num muted" aria-hidden="true">{megabytes(phase.received)}</span>
        {:else}
          <span class="num muted pct" aria-hidden="true">{pct}%</span>
        {/if}
      </div>
    {:else if phase.kind === "installing"}
      <p class="text"><span class="spinner" aria-hidden="true"></span>Installing {updater.name} {phase.version}. It restarts in a moment.</p>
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
  progress:focus, .update:focus { outline: none; }
  progress:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
</style>
