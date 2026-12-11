<script lang="ts">
  import { onMount, tick } from "svelte";
  import { store } from "./store.svelte";
  import { youtube } from "./youtube.svelte";
  import { removeQuestion, statusText, UPDATE_RULE } from "./youtube";
  import { ago } from "./update";
  import Icon from "./Icon.svelte";
  import InstallYourself from "./InstallYourself.svelte";

  const v = $derived(youtube.view);
  const signIn = $derived(store.settings.youtubeSignIn);
  const browsers = $derived(store.appInfo?.youtubeBrowsers ?? []);
  const busy = $derived(youtube.installing || youtube.updating || youtube.removing);

  // "Last checked" counts up while Settings is open.
  let now = $state(Date.now());
  onMount(() => {
    void youtube.refresh(false);
    const t = setInterval(() => (now = Date.now()), 15_000);
    return () => clearInterval(t);
  });
  const checkedAt = $derived(v?.checkedAt ?? null);
  $effect(() => {
    if (checkedAt !== null) now = Date.now();
  });

  let confirming = $state(false);
  let removeBtn = $state<HTMLButtonElement>();
  let keepBtn = $state<HTMLButtonElement>();

  // aria-disabled rather than disabled, so focus stays on the button while it checks and the
  // status line announces the outcome.
  function updateNow() {
    if (!busy) void youtube.update();
  }

  async function ask() {
    confirming = true;
    await tick();
    keepBtn?.focus();
  }
  async function settle(remove: boolean) {
    const removed = remove && (await youtube.remove());
    confirming = false;
    await tick();
    // The buttons go with AudioMosh's copy, so focus the section's status line instead.
    if (removed) document.getElementById("youtube-status")?.focus();
    else removeBtn?.focus();
  }
</script>

<div class="yt" data-testid="youtube-settings" data-installed={!!v?.managed}>
  <p class="status" id="youtube-status" tabindex="-1" data-testid="youtube-status">{statusText(v)}</p>

  {#if v?.managed}
    <dl>
      <dt>yt-dlp</dt>
      <dd class="num" data-testid="youtube-ytdlp-version">{v.managed.ytdlp}</dd>
      <dt>Deno</dt>
      <dd class="num" data-testid="youtube-deno-version">{v.managed.deno}</dd>
    </dl>
    <p class="muted small" data-testid="youtube-last-checked">
      {#if checkedAt !== null}
        Last checked <time datetime={new Date(checkedAt).toISOString()} title={new Date(checkedAt).toLocaleString()}>{ago(checkedAt, now)}</time>.
      {/if}
      {UPDATE_RULE}
    </p>
  {/if}

  <p class={`result ${youtube.updateResult?.failed ? "error" : "ok"}`} role="status" data-testid="youtube-result">{#if youtube.updateResult}<bdi>{youtube.updateResult.text}</bdi>{/if}</p>

  {#if v?.managed}
    {#if confirming}
      <div class="confirm" role="group" aria-labelledby="youtube-remove-q">
        <p id="youtube-remove-q">{removeQuestion(v)}</p>
        <div class="actions">
          <button type="button" class="btn btn-sm btn-danger solid" data-testid="youtube-remove-confirm" disabled={youtube.removing} onclick={() => void settle(true)}>
            {youtube.removing ? "Removing…" : "Remove"}
          </button>
          <button type="button" class="btn btn-sm" data-testid="youtube-remove-cancel" bind:this={keepBtn} disabled={youtube.removing} onclick={() => void settle(false)}>Cancel</button>
        </div>
      </div>
    {:else}
      <div class="actions">
        <button
          type="button"
          class="btn btn-sm"
          data-testid="youtube-update"
          aria-disabled={busy}
          aria-describedby="youtube-result"
          onclick={updateNow}
        >
          {#if youtube.updating}<span class="spinner" aria-hidden="true"></span>{:else}<Icon name="refresh" size={14} />{/if}
          Update now
        </button>
        <button type="button" class="btn btn-sm btn-danger" data-testid="youtube-remove" aria-disabled={busy} bind:this={removeBtn} onclick={() => busy || void ask()}>
          <Icon name="trash" size={14} />Remove…
        </button>
      </div>
    {/if}
  {:else if v && !v.system && !v.supported}
    <InstallYourself summary="Install it yourself" />
  {/if}

  <label class="check">
    <input
      type="checkbox"
      data-testid="youtube-signin"
      checked={signIn}
      aria-describedby="youtube-signin-help"
      onchange={(e) => void store.saveSettings({ youtubeSignIn: e.currentTarget.checked })}
    />
    <span>
      <span class="setting-label">Use my browser's YouTube sign-in</span>
      <span class="help" id="youtube-signin-help">For videos YouTube shows only to a signed-in account, such as age-restricted ones. When a video asks for a sign-in, yt-dlp reads the cookies of the browser you pick, on this computer, and downloads as your YouTube account. AudioMosh never reads or keeps the cookies, and nothing is sent to the room. YouTube may limit an account that is used this way.</span>
    </span>
  </label>

  {#if signIn}
    <div class="setting">
      <label class="setting-label" for="settings-youtube-browser">Browser</label>
      <select
        class="input"
        id="settings-youtube-browser"
        data-testid="youtube-browser"
        value={store.settings.youtubeBrowser}
        aria-describedby="youtube-browser-help"
        onchange={(e) => void store.saveSettings({ youtubeBrowser: e.currentTarget.value })}
      >
        {#each browsers as b (b.id)}<option value={b.id}>{b.label}</option>{/each}
      </select>
      <span class="help" id="youtube-browser-help">Pick a browser that is signed in to YouTube. Firefox is the most reliable. Chrome and Edge on Windows lock their cookies, so yt-dlp often cannot read them.</span>
    </div>
  {/if}
</div>

<style>
  .yt { display: flex; flex-direction: column; gap: 10px; font-size: 13px; }
  .status { overflow-wrap: anywhere; }
  .status:focus { outline: none; }
  .result { overflow-wrap: anywhere; }
  /* Kept in the page while empty, so the screen reader hears it when it fills, but takes no room. */
  .result:empty { margin-bottom: -10px; }
  .result.ok { color: var(--green-text); }
  .result.error { color: var(--red-text); }
  .small { font-size: 12px; }
  .check { display: flex; align-items: flex-start; gap: 10px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  select { max-width: 200px; }
  dl { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 6px 16px; margin: 0; }
  dt { color: var(--muted); }
  dd { margin: 0; overflow-wrap: anywhere; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .btn[aria-disabled="true"] { cursor: not-allowed; opacity: 0.5; }
  .btn[aria-disabled="true"]:hover { border-color: var(--border); }
  .spinner { width: 12px; height: 12px; }
  .confirm {
    display: flex; flex-direction: column; gap: 10px; padding: 10px 12px;
    border: 1px solid var(--red); border-radius: var(--radius-sm); background: var(--surface-2);
  }
</style>
