<script lang="ts">
  import { store } from "./store.svelte";
  import { fmtMegabytes } from "./util";
  import Icon from "./Icon.svelte";

  /** How to install yt-dlp, and Deno, which yt-dlp needs for YouTube. Nothing is run for the user. */
  const INSTALL: Record<string, { lead: string; commands: string[] }> = {
    macos: { lead: "With Homebrew:", commands: ["brew install yt-dlp deno"] },
    windows: { lead: "In a terminal:", commands: ["winget install yt-dlp.yt-dlp", "winget install DenoLand.Deno"] },
    linux: { lead: "From your package manager, or with pipx, plus Deno from deno.com:", commands: ['pipx install "yt-dlp[default]"'] },
  };

  let url = $state("");
  let input: HTMLInputElement;
  const busy = $derived(store.fetching !== null);
  const install = $derived(INSTALL[store.os] ?? INSTALL.linux);

  $effect(() => {
    void store.checkUrlSupport();
  });

  async function add() {
    if (busy || !url.trim()) return;
    if (await store.enqueueUrl(url)) url = "";
    input?.focus();
  }

  function cancel() {
    void store.cancelUrl();
  }

  let hint: HTMLDetailsElement | undefined = $state();
  // Opens for `FetchError::NeedYtDlp` ("... need yt-dlp ..."), and never closes against the user.
  $effect(() => {
    if (hint && store.linkError.includes("need yt-dlp")) hint.open = true;
  });
</script>

<div class="link" data-testid="queue-link">
  <!-- Enter in the field submits. The button is never a submit button: one that turned into
       one mid-click, as Cancel does when the fetch ends at once, would submit the form again. -->
  <form class="row" onsubmit={(e) => (e.preventDefault(), void add())}>
    <label class="sr-only" for="queue-link-input">Link to a song or video</label>
    <span class="lead" aria-hidden="true"><Icon name="link" size={14} /></span>
    <input
      id="queue-link-input"
      class="input"
      data-testid="queue-link-input"
      type="text"
      inputmode="url"
      placeholder={store.ytdlp === false ? "Paste a link to an audio file" : "Paste a link to a song or video"}
      autocomplete="off"
      spellcheck="false"
      maxlength="4096"
      aria-describedby="queue-link-status"
      aria-invalid={store.linkError ? "true" : undefined}
      bind:value={url}
      bind:this={input}
      oninput={() => (store.linkError = store.linkAdded = "")}
      readonly={busy}
    />
    <!-- One button that turns into Cancel, so focus stays on it while the link downloads. -->
    <button
      type="button"
      class="btn btn-sm"
      data-testid={busy ? "queue-link-cancel" : "queue-link-add"}
      disabled={!busy && !url.trim()}
      onclick={() => (busy ? cancel() : void add())}>{busy ? "Cancel" : "Add link"}</button
    >
  </form>
  <!-- Screen readers hear the phase and the title once. The byte count is for the eyes only. -->
  <p id="queue-link-status" class="sr-only" role="status">
    {#if store.fetching}
      {#if store.fetching.title}Downloading <bdi>{store.fetching.title}</bdi>{:else}Getting the link{/if}
    {:else if store.linkAdded}
      Added <bdi>{store.linkAdded}</bdi> to the queue.
    {/if}
  </p>
  {#if store.fetching || store.linkAdded}
    <div class="status muted" aria-hidden="true" data-testid="queue-link-status">
      {#if store.fetching}
        {@const f = store.fetching}
        <span class="spinner"></span>
        {#if !f.bytes && !f.title}Getting the link…{:else}Downloading{#if f.title}<span class="trunc name"><bdi>{f.title}</bdi></span>{/if}{#if f.bytes}<span class="num">· {fmtMegabytes(f.bytes)}</span>{/if}{/if}
      {:else}
        <Icon name="check" size={14} />Added<span class="trunc name"><bdi>{store.linkAdded}</bdi></span>to the queue.
      {/if}
    </div>
  {/if}
  {#if store.linkError}
    <p class="inline-error" role="alert" data-testid="queue-link-error"><bdi>{store.linkError}</bdi></p>
  {/if}
  {#if store.ytdlp === false}
    <details class="hint" data-testid="queue-link-ytdlp" bind:this={hint}>
      <summary>YouTube and other sites need yt-dlp</summary>
      <p>{install.lead}</p>
      {#each install.commands as c (c)}<code>{c}</code>{/each}
      <p>Then add the link again. Direct links to MP3, M4A, FLAC, Ogg Vorbis and WAV files work without it.</p>
    </details>
  {/if}
</div>

<style>
  .link { display: flex; flex-direction: column; gap: 6px; }
  .row { display: flex; align-items: center; gap: 8px; position: relative; }
  .lead { position: absolute; left: 11px; color: var(--muted); display: inline-grid; pointer-events: none; }
  .row .input { padding-left: 32px; min-height: 32px; }
  .row .btn { flex: none; }
  .status { display: flex; align-items: center; gap: 6px; font-size: 12px; min-width: 0; white-space: nowrap; }
  .status .name { color: var(--text); }
  .status .num, .status .spinner { flex: none; }
  .hint { font-size: 12px; color: var(--muted); }
  .hint summary { cursor: pointer; width: fit-content; }
  .hint p { margin-top: 4px; }
  .hint code { font-family: var(--mono); display: block; width: fit-content; margin-top: 4px; padding: 2px 8px; border-radius: 6px; background: var(--bg); border: 1px solid var(--border); color: var(--text); user-select: all; }
</style>
