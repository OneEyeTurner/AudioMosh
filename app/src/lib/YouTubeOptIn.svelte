<script lang="ts">
  import { tick } from "svelte";
  import { youtube } from "./youtube.svelte";
  import { NOTICE, progressAnnouncement, progressPercent, progressText } from "./youtube";
  import Icon from "./Icon.svelte";
  import InstallYourself from "./InstallYourself.svelte";

  let enableBtn = $state<HTMLButtonElement>();
  let cancelBtn = $state<HTMLButtonElement>();
  const pct = $derived(progressPercent(youtube.progress));

  // The button turns into the progress bar and Cancel, so focus moves to Cancel. Once links work
  // this block goes away and focus goes to the paste box; after a failure or a cancel it comes
  // back to the button.
  async function enable() {
    const done = youtube.install();
    await tick();
    cancelBtn?.focus();
    const ok = await done;
    await tick();
    if (ok) document.getElementById("queue-link-input")?.focus();
    else enableBtn?.focus();
  }
</script>

<div class="optin" data-testid="youtube-optin" data-installing={youtube.installing}>
  <p class="lead">YouTube and other sites need yt-dlp and Deno.</p>
  {#if youtube.installing}
    <div class="row">
      <progress max="100" value={pct} aria-label="Enabling YouTube links"></progress>
      <button type="button" class="btn btn-sm" data-testid="youtube-cancel" bind:this={cancelBtn} onclick={() => void youtube.cancel()}>Cancel</button>
    </div>
    <p class="muted small trunc" aria-hidden="true" data-testid="youtube-progress">{progressText(youtube.progress)}</p>
  {:else}
    <div class="row">
      <button type="button" class="btn btn-sm btn-primary" data-testid="youtube-enable" bind:this={enableBtn} onclick={() => void enable()}>
        <Icon name="download" size={14} />Enable YouTube links
      </button>
      <span class="muted small">Downloads both from their GitHub releases.</span>
    </div>
  {/if}
  <p class="sr-only" role="status">{youtube.installing ? progressAnnouncement(youtube.progress) : ""}</p>
  <p class="muted small" data-testid="youtube-notice">{NOTICE}</p>
  {#if youtube.installError}
    <p class="inline-error" role="alert" data-testid="youtube-error"><bdi>{youtube.installError}</bdi></p>
  {/if}
  <InstallYourself summary="Install it yourself" />
</div>

<style>
  .optin {
    display: flex; flex-direction: column; gap: 6px; padding: 10px 12px; font-size: 13px;
    border: 1px solid var(--border); border-radius: var(--radius-sm); background: var(--surface-2);
  }
  .lead { color: var(--text); }
  .row { display: flex; align-items: center; flex-wrap: wrap; gap: 8px 10px; min-height: 28px; }
  .row .btn { flex: none; }
  .small { font-size: 12px; }
  progress {
    flex: 1; min-width: 80px; height: 6px; border: 0; border-radius: 999px; overflow: hidden;
    appearance: none; background: var(--bg);
  }
  progress::-webkit-progress-bar { background: var(--bg); border-radius: 999px; }
  progress::-webkit-progress-value { background: var(--live); border-radius: 999px; }
</style>
