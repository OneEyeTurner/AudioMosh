<script lang="ts">
  import { onMount, tick } from "svelte";
  import { store } from "./store.svelte";
  import { updater } from "./updater.svelte";
  import { MOVED, actionLabel, ago, canCheck, checkStatus, everyText, megabytes, percent } from "./update";
  import * as api from "./api";
  import Icon from "./Icon.svelte";

  const s = $derived(updater.state);
  const phase = $derived(s.phase);
  const status = $derived(checkStatus(s, updater.version, updater.name));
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

  async function releases() {
    try {
      await api.openPage("latest");
    } catch (e) {
      store.toast(e instanceof Error ? e.message : String(e));
    }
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
  {#if updater.moved}
    <!-- AudioMosh Dev no longer updates: say where its testers go instead of the blocker. -->
    <div class="moved" data-testid="update-moved">
      <p><b>{MOVED.title}</b> {MOVED.steps}</p>
      <p class="muted">{MOVED.stays}</p>
      <div class="actions">
        <button type="button" class="btn" data-testid="update-moved-releases" onclick={() => void releases()}>
          <Icon name="external" size={14} />Open Releases
        </button>
      </div>
    </div>
  {:else}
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
      {updater.name} also checks on its own {everyText(updater.channel)}.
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
        <Icon name="download" size={14} />{actionLabel(inRoom)}
      </button>
    {/if}
  </div>
  {/if}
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
  .moved { display: flex; flex-direction: column; gap: 8px; }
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
