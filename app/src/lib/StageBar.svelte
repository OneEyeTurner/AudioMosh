<script lang="ts">
  import type { NowPlayingView, SongView } from "./api";
  import { store } from "./store.svelte";
  import { vars } from "./actions";
  import { fmtElapsed } from "./util";
  import { repeatLabel, repeatWords, toggleLoop } from "./repeat";
  import { effectsLabel, effectsWords, playMs, trackPos } from "./effects";
  import EffectsPanel from "./EffectsPanel.svelte";
  import { LABELS, keyId, pressStatus, type MediaKey } from "./presses";
  import Icon from "./Icon.svelte";
  import VolumeSlider from "./VolumeSlider.svelte";

  // Draws only what `np.can` allows. Later controls (seek, pitch) arrive as new flags in `can`,
  // set only for queued tracks, and a control here for each.
  // `song` is what a live share's player plays, if its owner shows it.
  let { np, song, ownerName }: { np: NowPlayingView; song?: SongView; ownerName: string } = $props();
  /** What the controls name: the song, else the queue entry's title or the share's label. */
  const named = $derived(song?.title ?? np.title);

  const live = $derived(np.kind === "live");
  // "Your audio" already names your own live share and what it plays.
  const own = $derived(live && np.role === "owner");
  // The local volume changes what you hear only while you hear the stage.
  const hearing = $derived(
    np.can.volume && (store.listen.kind !== "solo" || (store.listen.member === np.key.member && store.listen.source === np.key.source)),
  );
  const mark = $derived(store.stageTrack?.entry === np.entry && store.stageTrack?.play === np.play ? (store.stageTrack?.mark ?? null) : null);
  const looping = $derived(np.repeat.kind === "loop");
  // Everyone sees that the track plays again. Whoever may loop it has the Loop button instead of
  // the "Loop" chip; a count still shows.
  const repeatChip = $derived(np.can.repeat && looping ? "" : repeatLabel(np.repeat));
  function loop() {
    if (np.entry !== null) void store.intent({ kind: "setRepeat", id: np.entry, repeat: toggleLoop(np.repeat) });
  }
  // Only a queued track has a length (`view.rs` sends none for a share). The bar counts the
  // time the play takes at its speed, and follows the track through a speed change.
  const length = $derived(np.durationMs);
  const total = $derived(length === null ? null : playMs(length, np.effects));

  let now = $state(performance.now());
  $effect(() => {
    if (mark === null) return;
    now = performance.now();
    const t = setInterval(() => (now = performance.now()), 500);
    return () => clearInterval(t);
  });
  /** Where the play is in the track, in track ms. */
  const pos = $derived(mark === null ? null : Math.min(trackPos(mark, now), length ?? Infinity));
  const elapsed = $derived(pos === null ? null : (pos * 100) / np.effects.speed);
  const done = $derived(pos !== null && length ? `${(100 * pos) / length}%` : "0%");

  const fxLabel = $derived(effectsLabel(np.effects));
  let fxOpen = $state(false);
  $effect(() => {
    if (!np.can.effects) fxOpen = false;
  });

  // A live share's player keys, in the order players draw them, each where the room lets this
  // member press it. The engine sets the flags; one press waits for its answer at a time.
  const KEYS = [
    { action: "previous", icon: "previous" },
    { action: "playPause", icon: "playPause" },
    { action: "next", icon: "skip" },
  ] as const satisfies readonly { action: MediaKey; icon: string }[];
  const keys = $derived(live ? KEYS.filter((k) => np.can[k.action]) : []);
  const mine = $derived(store.press?.key === keyId(np.key) ? store.press : null);
  const waiting = $derived(store.press?.state === "waiting");
  const status = $derived(pressStatus(store.press, np.key));
</script>

<div class="bar" role="group" aria-label="Stage controls" data-testid="stage-bar">
  <span class="chip kind" class:live data-testid="stage-kind">
    {#if live}<i class="dot live" aria-hidden="true"></i>Live<span class="sr-only"> share by <bdi>{ownerName}</bdi></span>
    {:else}<Icon name="file" size={11} />Queued<span class="sr-only"> track from <bdi>{ownerName}</bdi></span>{/if}
  </span>
  {#if repeatChip}
    <span class="chip repeat" data-testid="stage-repeat"><Icon name="repeat" size={11} /><span aria-hidden="true">{repeatChip}</span><span class="sr-only">{repeatWords(np.repeat)}</span></span>
  {/if}
  {#if fxLabel}
    <span class="chip effects" data-testid="stage-effects"><Icon name="sliders" size={11} /><span aria-hidden="true">{fxLabel}</span><span class="sr-only">Effects: {effectsWords(np.effects)}</span></span>
  {/if}
  {#if song && !own}
    <!-- The card's title is the song now, so the bar keeps the share's label beside it. -->
    <span class="song trunc muted" data-testid="stage-song"><bdi>{np.title}</bdi>{" · "}<bdi>{song.title}</bdi>{#if song.artist}<span class="sr-only">{" by "}<bdi>{song.artist}</bdi></span>{/if}{#if song.paused}<span class="sr-only">{", paused"}</span>{/if}</span>
  {/if}
  {#if elapsed !== null || total !== null}
    <span class="time num muted" data-testid="stage-time">
      {#if elapsed !== null}
        <span><span class="sr-only">Played </span>{fmtElapsed(elapsed)}</span>
        {#if total}<span class="track" aria-hidden="true"><i use:vars={{ "--done": done }}></i></span>{/if}
      {/if}
      {#if total !== null}<span><span class="sr-only">{elapsed === null ? "Length " : " of "}</span>{fmtElapsed(total)}</span>{/if}
    </span>
  {/if}
  <span class="end">
    {#if keys.length}
      <span class="keys" role="group" aria-label={`${ownerName}'s player`} data-testid="stage-keys">
        {#each keys as k (k.action)}
          <!-- aria-disabled, not disabled, so a key that waits keeps the keyboard focus. -->
          <button
            class="icon-btn key"
            class:done={mine?.state === "done" && mine.action === k.action}
            data-testid={`stage-${k.action}`}
            aria-label={`${LABELS[k.action]}, ${named}`}
            title={LABELS[k.action]}
            aria-disabled={waiting}
            class:busy={mine?.state === "waiting" && mine.action === k.action}
            onclick={() => void store.pressKey(np.key, k.action)}
          >
            <Icon name={mine?.state === "done" && mine.action === k.action ? "check" : k.icon} size={15} />
          </button>
        {/each}
        <span class="sr-only" aria-live="polite" data-testid="stage-key-status">{status}</span>
      </span>
    {/if}
    {#if hearing}
      <span class="vol" data-testid="stage-volume"><Icon name="speaker" size={14} /><VolumeSlider member={np.key.member} source={np.key.source} label={`the stage, ${named}`} testid="stage-volume-slider" /></span>
    {/if}
    {#if np.can.effects}
      <button class="btn btn-sm" data-testid="stage-effects-open" aria-expanded={fxOpen} aria-controls="stage-effects-panel" title="Speed, bass boost and reverb for everyone" onclick={() => (fxOpen = !fxOpen)}>
        <Icon name="sliders" size={14} />Effects<span class="sr-only"> for <bdi>{np.title}</bdi></span>
      </button>
    {/if}
    {#if np.can.repeat}
      <button class="btn btn-sm loop" data-testid="stage-loop" aria-pressed={looping} title={looping ? "Stop looping" : "Play this track again until you turn Loop off"} onclick={loop}>
        <Icon name="repeat" size={14} />Loop<span class="sr-only"> <bdi>{np.title}</bdi></span>
      </button>
    {/if}
    {#if np.can.skip}
      <button class="btn btn-sm" data-testid="stage-skip" onclick={() => np.entry !== null && void store.intent({ kind: "skip", id: np.entry })}>
        <Icon name="skip" size={14} />Skip<span class="sr-only"> <bdi>{np.title}</bdi></span>
      </button>
    {/if}
  </span>
  {#if fxOpen && np.can.effects && np.entry !== null}
    <!-- A new track on stage gets a fresh panel, so nothing meant for the last one reaches it. -->
    {#key np.entry}
      <EffectsPanel id={np.entry} effects={np.effects} title={np.title} panelId="stage-effects-panel" testid="stage-fx" />
    {/key}
  {/if}
</div>

<style>
  /* 12px padding plus a 28px small button and its border, so the bar keeps its height with no Skip. */
  .bar { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; padding-top: 12px; border-top: 1px solid var(--border); min-height: 41px; }
  .kind, .repeat, .effects { flex: none; }
  .repeat, .effects { color: var(--accent-text); border-color: var(--accent); background: var(--live-soft); }
  .loop[aria-pressed="true"] { background: var(--live-soft); color: var(--accent-text); border-color: var(--accent); }
  .kind.live { color: var(--green-text); border-color: var(--green); }
  .kind .dot { width: 6px; height: 6px; }
  .song { flex: 1 1 160px; min-width: 0; font-size: 12px; }
  .time { display: inline-flex; align-items: center; gap: 8px; font-size: 12px; flex: 1 1 160px; min-width: 0; }
  .track { flex: 1; min-width: 40px; max-width: 280px; height: 4px; border-radius: 2px; background: var(--border); overflow: hidden; }
  .track i { display: block; height: 100%; width: var(--done, 0%); background: var(--live); }
  .end { display: flex; align-items: center; gap: 12px; margin-left: auto; min-width: 0; }
  .vol { display: flex; align-items: center; gap: 6px; width: 190px; min-width: 120px; color: var(--muted); }
  .vol :global(svg) { flex: none; }
  .keys { display: flex; align-items: center; gap: 2px; }
  .key[aria-disabled="true"] { cursor: default; }
  .key[aria-disabled="true"]:not(.busy) { opacity: 0.45; }
  .key.busy { color: var(--accent-text); border-color: var(--accent); animation: waiting 1s ease-in-out infinite alternate; }
  .key.done { color: var(--green-text); }
  @keyframes waiting { to { opacity: 0.45; } }
</style>
