<script lang="ts">
  import { store } from "./store.svelte";
  import { youtube } from "./youtube.svelte";
  import { offer } from "./youtube";
  import { fmtMegabytes } from "./util";
  import Icon from "./Icon.svelte";
  import InstallYourself from "./InstallYourself.svelte";
  import YouTubeOptIn from "./YouTubeOptIn.svelte";

  let url = $state("");
  let input: HTMLInputElement;
  const busy = $derived(store.fetching !== null);
  // The bar stays one line: the offer shows while the box is in use, holds a link, or answered one.
  let using = $state(false);
  let box: HTMLElement;
  const wanted = $derived(using || !!url.trim() || !!store.linkError || youtube.installing);
  const shown = $derived(wanted ? offer(youtube.view) : "none");

  $effect(() => {
    void youtube.refresh(true);
  });

  async function add() {
    if (busy || !url.trim()) return;
    youtube.justEnabled = false;
    if (await store.enqueueUrl(url)) url = "";
    // The error may be yt-dlp missing, or the user may just have installed it.
    else if (store.linkError) void youtube.refresh(true);
    input?.focus();
  }

  function cancel() {
    void store.cancelUrl();
  }

  let hintOpen = $state(false);
  // Where AudioMosh cannot install yt-dlp, the commands open for `FetchError::NeedYtDlp`
  // ("... need yt-dlp ..."), and never close against the user.
  $effect(() => {
    if (store.linkError.includes("need yt-dlp")) hintOpen = true;
  });
</script>

<div
  class="link"
  data-testid="queue-link"
  bind:this={box}
  onfocusin={() => (using = true)}
  onfocusout={(e) => { if (e.relatedTarget instanceof Node && !box.contains(e.relatedTarget)) using = false; }}
>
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
      placeholder={youtube.ytdlp === false ? "Paste a link to an audio file" : "Paste a link to a song or video"}
      autocomplete="off"
      spellcheck="false"
      maxlength="4096"
      aria-describedby="queue-link-status"
      aria-invalid={store.linkError ? "true" : undefined}
      bind:value={url}
      bind:this={input}
      oninput={() => {
        store.linkError = store.linkAdded = "";
        youtube.justEnabled = false;
      }}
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
    {:else if youtube.justEnabled}
      YouTube links are on.
    {/if}
  </p>
  {#if store.fetching || store.linkAdded || youtube.justEnabled}
    <div class="status muted" aria-hidden="true" data-testid="queue-link-status">
      {#if store.fetching}
        {@const f = store.fetching}
        <span class="spinner"></span>
        {#if !f.bytes && !f.title}Getting the link…{:else}Downloading{#if f.title}<span class="trunc name"><bdi>{f.title}</bdi></span>{/if}{#if f.bytes}<span class="num">· {fmtMegabytes(f.bytes)}</span>{/if}{/if}
      {:else if store.linkAdded}
        <Icon name="check" size={14} />Added<span class="trunc name"><bdi>{store.linkAdded}</bdi></span>to the queue.
      {:else}
        <span class="on" data-testid="youtube-on"><Icon name="check" size={14} />YouTube links are on. Paste a link to a video.</span>
      {/if}
    </div>
  {/if}
  {#if store.linkError}
    <p class="inline-error" role="alert" data-testid="queue-link-error"><bdi>{store.linkError}</bdi></p>
  {/if}
  {#if shown === "enable"}
    <YouTubeOptIn />
  {:else if shown === "commands"}
    <InstallYourself summary="YouTube and other sites need yt-dlp" bind:open={hintOpen} />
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
  .on { display: inline-flex; align-items: center; gap: 6px; color: var(--green-text); }
</style>
