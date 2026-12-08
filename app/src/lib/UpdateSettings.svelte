<script lang="ts">
  import { onMount, tick } from "svelte";
  import { store } from "./store.svelte";
  import { updater } from "./updater.svelte";
  import { DEV_HELP, DEV_LABEL, DEV_OFF_HELP, actionLabel, ago, canCheck, channelFor, channelLocked, checkStatus, everyText, megabytes, percent } from "./update";
  import Icon from "./Icon.svelte";

  const s = $derived(updater.state);
  const phase = $derived(s.phase);
  const status = $derived(checkStatus(s, updater.version, updater.channel));
  const dev = $derived(updater.channel === "dev");
  // The checkbox waits while its save runs, and while the user downloads or installs an update
  // of this channel. A copy that cannot update keeps the setting for when it can, and says why.
  let saving = $state(false);
  const locked = $derived(saving || channelLocked(s));
  const enabled = $derived(canCheck(s));
  // Entering a room counts: a restart would cut the join short.
  const inRoom = $derived(store.phase !== "lobby");
  const pct = $derived(phase.kind === "downloading" ? percent(phase.received, phase.total) : null);

  // "Last checked" counts up while Settings is open.
  let now = $state(Date.now());
  onMount(() => {
    const t = setInterval(() => (now = Date.now()), 15_000);
    return () => clearInterval(t);
  });
  const lastAt = $derived(s.last?.at ?? null);
  $effect(() => {
    if (lastAt !== null) now = Date.now();
  });

  let bar = $state<HTMLProgressElement>();
  let restartBtn = $state<HTMLButtonElement>();
  let checkBtn = $state<HTMLButtonElement>();

  // The restart button and the progress bar come and go with the phase. When the one that had
  // focus goes, put focus on the Check button, which always stays.
  $effect(() => {
    void phase.kind;
    void tick().then(() => {
      if (!document.activeElement || document.activeElement === document.body) checkBtn?.focus();
    });
  });

  // Saved first, because Rust reads the setting to pick the feed. Then the updater checks the new
  // channel, which offers "Go back to stable" on a dev build. A failed save puts the box back.
  async function toggle(checked: boolean) {
    const patch = channelFor(checked);
    saving = true;
    const err = await store.saveSettings(patch);
    saving = false;
    if (err === null) updater.switched(patch.updateChannel);
  }

  // aria-disabled rather than disabled, so focus stays on the button while it checks and the
  // status line announces the outcome.
  function checkNow() {
    if (enabled) void updater.check(true);
  }

  // The restart button goes away during the download, so focus follows the progress bar, and
  // comes back to the button if the update asks again.
  async function restart() {
    const done = updater.install();
    await tick();
    (bar ?? checkBtn)?.focus();
    await done;
    await tick();
    if (!document.activeElement || document.activeElement === document.body) (restartBtn ?? checkBtn)?.focus();
  }
</script>

<div class="updates" data-testid="update-settings" data-phase={phase.kind} data-checking={s.checking}>
  <label class="check">
    <input
      type="checkbox"
      data-testid="update-dev"
      checked={dev}
      disabled={locked}
      aria-describedby="update-dev-help"
      onchange={(e) => void toggle(e.currentTarget.checked)}
    />
    <span>
      <span class="setting-label">{DEV_LABEL}</span>
      <span class="help" id="update-dev-help" data-testid="update-dev-help">{dev ? `${DEV_HELP} ${DEV_OFF_HELP}` : DEV_HELP}</span>
    </span>
  </label>

  <p class={`status ${status.tone}`} id="update-status" role="status" data-testid="update-status">{#if status.text}<bdi>{status.text}</bdi>{/if}</p>

  {#if phase.kind === "downloading"}
    <div class="progress">
      <progress bind:this={bar} tabindex="-1" max="100" value={pct} aria-label="Download progress"></progress>
      {#if pct === null}
        <span class="num muted" aria-hidden="true">{megabytes(phase.received)}</span>
      {:else}
        <span class="num muted pct" aria-hidden="true">{pct}%</span>
      {/if}
    </div>
  {/if}

  {#if s.allowed.kind === "yes"}
    <p class="muted small" data-testid="update-last-checked">
      {#if s.last}
        Last checked <time datetime={new Date(s.last.at).toISOString()} title={new Date(s.last.at).toLocaleString()}>{ago(s.last.at, now)}</time>.
      {:else}
        Not checked yet.
      {/if}
      AudioMosh also checks on its own {everyText(updater.channel)}.
    </p>
  {/if}

  <div class="actions">
    <button
      type="button"
      class="btn"
      data-testid="update-check"
      aria-disabled={!enabled}
      aria-describedby="update-status"
      bind:this={checkBtn}
      onclick={checkNow}
    >
      {#if s.checking && phase.kind !== "downloading"}<span class="spinner" aria-hidden="true"></span>{:else}<Icon name="refresh" size={14} />{/if}
      Check for updates
    </button>
    {#if phase.kind === "ready"}
      <button type="button" class="btn btn-primary" data-testid="update-restart" bind:this={restartBtn} onclick={restart}>
        <Icon name="download" size={14} />{actionLabel(inRoom, phase.toStable)}
      </button>
    {/if}
  </div>
</div>

<style>
  .updates { display: flex; flex-direction: column; gap: 10px; font-size: 13px; }
  .status { overflow-wrap: anywhere; }
  /* Kept in the page while empty, so the screen reader hears it when it fills, but takes no room. */
  .status:empty { margin-bottom: -10px; }
  .status.ok { color: var(--green-text); }
  .status.accent { color: var(--accent-text); font-weight: 500; }
  .status.error { color: var(--red-text); }
  .small { font-size: 12px; }
  .check { display: flex; align-items: flex-start; gap: 10px; cursor: pointer; }
  .check input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 2px 0 0; flex: none; }
  .check input:disabled, .check input:disabled + span { cursor: not-allowed; opacity: 0.6; }
  .check > span { display: flex; flex-direction: column; gap: 2px; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .btn[aria-disabled="true"] { cursor: not-allowed; opacity: 0.5; }
  .btn[aria-disabled="true"]:hover { border-color: var(--border); }
  .spinner { width: 12px; height: 12px; }
  .progress { display: flex; align-items: center; gap: 10px; }
  .pct { min-width: 4ch; text-align: right; }
  progress {
    flex: 1; height: 6px; border: 0; border-radius: 999px; overflow: hidden;
    appearance: none; background: var(--surface-2);
  }
  progress::-webkit-progress-bar { background: var(--surface-2); border-radius: 999px; }
  progress::-webkit-progress-value { background: var(--live); border-radius: 999px; }
  progress:focus { outline: none; }
  progress:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
</style>
