<script lang="ts">
  import { onMount } from "svelte";
  import type { HandoffPolicy, ShareSpec } from "./api";
  import { store } from "./store.svelte";
  import Icon from "./Icon.svelte";
  import MyMenuAlien from "./MyMenuAlien.svelte";

  let { onclose }: { onclose: () => void } = $props();

  type Tab = "apps" | "everything" | "device" | "tone";
  const TABS: { id: Tab; label: string }[] = [
    { id: "apps", label: "Apps" },
    { id: "everything", label: "Everything" },
    { id: "device", label: "Input device" },
    { id: "tone", label: "Test tone" },
  ];

  let dlg: HTMLDialogElement;
  let tab = $state<Tab>("apps");
  // The apps shared last time, if Settings remembers them. Apps not playing now stay unticked.
  let checked = $state<string[]>(store.settings.rememberShare ? [...store.settings.lastApps] : []);
  let device = $state("");
  let hz = $state(440);
  let label = $state("");
  let touched = false;
  let error = $state("");
  let busy = $state(false);
  /** The user's pick, kept across tabs. Null follows the default. */
  let picked = $state<HandoffPolicy | null>(null);
  /** "Show what's playing" as the user set it on this tab. Null follows the default, and a new
   * tab starts from its own, so a switch turned on for a music player never carries over to
   * "Everything". */
  let showPicked = $state<boolean | null>(null);

  const picks = $derived(store.apps.filter((a) => checked.includes(a.name)).map((a) => ({ name: a.name, binary: a.binary })));

  const defaultLabel = $derived.by(() => {
    if (tab === "apps") return picks.length > 2 ? `${picks[0].name} +${picks.length - 1}` : picks.map((p) => p.name).join(" + ") || "Apps";
    if (tab === "everything") return "Everything";
    if (tab === "device") return device || "Input device";
    return `Test tone ${hz} Hz`;
  });
  $effect(() => {
    const d = defaultLabel;
    if (!touched) label = d.slice(0, 64);
  });

  const spec = $derived<ShareSpec | null>(
    tab === "apps" ? (picks.length ? { kind: "apps", apps: picks } : null)
    : tab === "everything" ? { kind: "everything" }
    : tab === "device" ? { kind: "device", device: device || null }
    : Number.isFinite(hz) && hz >= 20 && hz <= 20000 ? { kind: "tone", hz } : null,
  );

  const hasPlayer = $derived(tab === "apps" || tab === "everything");
  // On for an app share of music players only. A browser's or a video player's title is
  // whatever its tab or file is called, and "Everything" could show any player.
  const showDefault = $derived(tab === "apps" && picks.length > 0 && store.apps.filter((a) => checked.includes(a.name)).every((a) => a.knownPlayer));
  const show = $derived(showPicked ?? showDefault);

  const support = $derived(store.handoffFor(tab));
  const canSilence = $derived(!!support && (support.pause || support.mute));
  /** The pick, or the default where the pick is not possible for this tab. */
  const handoff = $derived.by<HandoffPolicy>(() => {
    if (!support) return "off";
    if (picked === "off" || (picked === "pause" && support.pause) || (picked === "mute" && support.mute)) return picked;
    return support.default;
  });
  const HANDOFF_OPTIONS = $derived([
    {
      value: "pause" as const,
      label: tab === "everything" ? "Pause my players" : "Pause my player",
      reason: support?.pause ? "" : "Not available on this system",
    },
    {
      value: "mute" as const,
      label: "Mute this app",
      reason: support?.mute ? "" : tab === "everything" ? "Everything cannot be muted" : "Not available on this system",
    },
    { value: "off" as const, label: "Do nothing", reason: "" },
  ]);

  onMount(() => {
    dlg.showModal();
    void store.loadApps();
    void store.loadInputs();
  });

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!spec || busy) return;
    busy = true;
    error = "";
    try {
      await store.startShare(spec, label.trim() || defaultLabel, support ? handoff : null, hasPlayer ? show : null);
      if (spec.kind === "apps" && store.settings.rememberShare) void store.saveSettings({ lastApps: picks.map((p) => p.name) }, false);
      onclose();
    } catch (err) {
      error = err instanceof Error ? err.message : String(err);
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={dlg} class="sheet card" data-testid="share-sheet" aria-labelledby="share-title" onclose={onclose}>
  <form onsubmit={submit}>
    <header>
      <h2 id="share-title">Share audio</h2>
      <button type="button" class="icon-btn" aria-label="Close" onclick={() => dlg.close()}><Icon name="close" /></button>
    </header>

    <div class="tabs" role="tablist" aria-label="What to share">
      {#each TABS as t (t.id)}
        <button type="button" role="tab" id={`tab-${t.id}`} data-testid={`share-tab-${t.id}`} aria-selected={tab === t.id} aria-controls="share-panel" onclick={() => { if (tab !== t.id) showPicked = null; tab = t.id; error = ""; }}>{t.label}</button>
      {/each}
    </div>

    <div class="panel" id="share-panel" role="tabpanel" aria-labelledby={`tab-${tab}`}>
      {#if tab === "apps"}
        <div class="row">
          <p class="muted">Pick the apps whose sound you share.</p>
          <button type="button" class="btn btn-sm" data-testid="app-refresh" disabled={store.appsLoading} onclick={() => void store.loadApps()}><Icon name="refresh" size={14} />Refresh</button>
        </div>
        {#if store.appsError}
          <p class="inline-error" data-testid="apps-error">{store.appsError}</p>
        {:else if store.appsLoading && !store.apps.length}
          <p class="muted">Looking for apps...</p>
        {:else if !store.apps.length}
          <p class="muted">No app is playing audio. Start something, then refresh.</p>
        {:else}
          <ul class="apps">
            {#each store.apps as a (a.name)}
              <li>
                <label>
                  <input type="checkbox" data-testid={`app-check-${a.name}`} value={a.name} bind:group={checked} />
                  <span class="trunc"><bdi>{a.name}</bdi></span>
                  {#if a.binary && a.binary !== a.name}<span class="muted trunc bin"><bdi>{a.binary}</bdi></span>{/if}
                </label>
              </li>
            {/each}
          </ul>
        {/if}
        {#if !store.appsError}<p class="help volume-hint" data-testid="app-volume-hint">Turn the player itself up to full, and use the system or mixer volume to set how loud you hear it. Friends get the full level either way.</p>{/if}
      {:else if tab === "everything"}
        <p>Shares all system audio. AudioMosh and Discord are skipped, so the room does not echo back into itself or into your call.</p>
        {#if store.os === "windows"}<p class="inline-warning" data-testid="windows-everything-warning" role="note"><Icon name="warning" size={14} /><span>On Windows this also shares Discord. Only AudioMosh can be skipped, so your friends' voices would play back into the room. Share individual apps instead, or mute Discord's voice output.</span></p>
        {:else if store.os === "macos"}<p class="inline-warning" data-testid="macos-everything-warning" role="note"><Icon name="warning" size={14} /><span>AudioMosh cannot tell on macOS whether Discord is sharing your screen with audio. Before you share everything, stop any screen share with audio and join your Discord call. If Discord restarts, share again.</span></p>{/if}
      {:else if tab === "device"}
        <label class="field"><span>Input device</span>
          <select class="input" data-testid="device-select" bind:value={device}>
            <option value="">System default input</option>
            {#each store.inputDevices as d (d)}<option value={d}>{d}</option>{/each}
          </select>
        </label>
        {#if store.inputsError}<p class="inline-error" data-testid="inputs-error">{store.inputsError}</p>{/if}
      {:else}
        <label class="field"><span>Frequency (Hz)</span>
          <input class="input num" type="number" min="20" max="20000" step="1" data-testid="tone-hz" bind:value={hz} />
        </label>
        <p class="muted">A steady tone to check that friends can hear you.</p>
      {/if}
    </div>

    {#if support}
      <fieldset class="handoff" data-testid="handoff-choice" aria-describedby="handoff-help">
        <legend>When someone else takes the stage</legend>
        {#if canSilence}
          {#each HANDOFF_OPTIONS as o (o.value)}
            <label class:off={!!o.reason}>
              <input type="radio" name="handoff" value={o.value} data-testid={`handoff-${o.value}`} checked={handoff === o.value} disabled={!!o.reason} onchange={() => (picked = o.value)} />
              <span>{o.label}</span>
              {#if o.reason}<span class="muted reason">{o.reason}</span>{/if}
            </label>
          {/each}
          <p class="muted help" id="handoff-help">Your app comes back when your share is on stage again, and when you stop sharing or leave. {#if store.os === "macos" && tab === "everything"}Pause reaches Spotify and Music. Friends who hear your share hear the pause too.{:else if store.os === "macos"}Pause reaches Spotify and Music, and mutes any other app instead. Friends who hear your share hear a pause too, but a muted app still plays to them.{:else if store.os === "windows" && tab === "everything"}Friends who hear your share hear the pause too.{:else}Friends who hear your share hear the silence too.{/if}{#if tab !== "everything"} With Pause, a paused player also starts when someone picks your share for the stage.{/if}</p>
        {:else}
          <p class="muted help" id="handoff-help">Pausing or muting the shared app while someone else is on stage is not available on this system yet.</p>
        {/if}
      </fieldset>
    {/if}

    {#if hasPlayer}
      <div class="show" data-testid="show-playing-choice">
        <label>
          <input type="checkbox" data-testid="show-playing-check" checked={show} aria-describedby="show-playing-help" onchange={(e) => (showPicked = e.currentTarget.checked)} />
          <span>Show what's playing</span>
        </label>
        <p class="muted help" id="show-playing-help">
          {tab === "everything"
            ? "Friends see the title, artist and cover of the player that plays. Off by default: it could be a browser tab or a video."
            : "Friends see the title, artist and cover from this app's player. On by default for music players."}{#if store.os === "macos"}{" macOS asks once whether AudioMosh may read the player."}{/if}
        </p>
      </div>
    {/if}

    <label class="field"><span>Label</span>
      <input class="input" data-testid="share-label" maxlength="64" bind:value={label} oninput={() => (touched = true)} />
    </label>

    {#if error}<p class="inline-error" role="alert" data-testid="share-error">{error}</p>{/if}

    <footer>
      <button type="button" class="btn" data-testid="share-cancel" onclick={() => dlg.close()}>Cancel</button>
      <button class="btn btn-primary" data-testid="share-submit" disabled={!spec || busy}>{#if busy}<span class="spinner"></span>{/if}Share</button>
    </footer>
  </form>
  <MyMenuAlien />
</dialog>

<style>
  .sheet {
    width: min(480px, calc(100vw - 32px)); max-height: calc(100vh - 32px); padding: 0; margin: auto;
    color: var(--text); box-shadow: var(--shadow); overflow: auto;
  }
  .sheet::backdrop { background: rgba(5, 6, 10, 0.6); backdrop-filter: blur(3px); }
  form { display: flex; flex-direction: column; gap: 14px; padding: 18px; }
  header, footer, .row { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  footer { justify-content: flex-end; }
  h2 { margin: 0; font-size: 17px; }
  .tabs { display: flex; gap: 4px; padding: 3px; background: var(--bg); border: 1px solid var(--border); border-radius: var(--radius-sm); }
  .tabs button { flex: 1; min-height: 30px; padding: 0 6px; background: transparent; border: 0; border-radius: 7px; color: var(--muted); font-weight: 500; white-space: nowrap; }
  .tabs button:hover { color: var(--text); }
  .tabs button[aria-selected="true"] { background: var(--accent-strong); color: #fff; }
  .panel { display: flex; flex-direction: column; gap: 10px; min-height: 130px; }
  .apps { display: flex; flex-direction: column; gap: 2px; max-height: 220px; overflow: auto; border: 1px solid var(--border); border-radius: var(--radius-sm); padding: 4px; }
  .apps label { display: flex; align-items: center; gap: 10px; padding: 6px 8px; border-radius: 8px; cursor: pointer; }
  .apps label:hover { background: var(--surface-2); }
  .apps input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 0; flex: none; }
  .bin { font-size: 12px; margin-left: auto; max-width: 45%; }
  .field { display: flex; flex-direction: column; gap: 6px; font-weight: 500; font-size: 13px; }
  .handoff { display: flex; flex-direction: column; gap: 4px; margin: 0; padding: 10px 12px; border: 1px solid var(--border); border-radius: var(--radius-sm); }
  .handoff legend { padding: 0 4px; font-weight: 500; font-size: 13px; }
  .handoff label { display: flex; align-items: center; gap: 8px; min-height: 28px; cursor: pointer; }
  .handoff label.off { cursor: not-allowed; color: var(--muted); }
  .handoff input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 0; flex: none; }
  .handoff .reason { font-size: 12px; margin-left: auto; text-align: right; }
  .handoff .help { font-size: 12px; margin-top: 2px; }
  .show { display: flex; flex-direction: column; gap: 2px; padding: 10px 12px; border: 1px solid var(--border); border-radius: var(--radius-sm); }
  .show label { display: flex; align-items: center; gap: 8px; min-height: 28px; cursor: pointer; font-weight: 500; font-size: 13px; }
  .show input { accent-color: var(--accent-strong); width: 16px; height: 16px; margin: 0; flex: none; }
  .show .help { font-size: 12px; }
  .volume-hint { margin-top: 8px; }
</style>
