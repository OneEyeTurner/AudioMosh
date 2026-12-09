<script lang="ts">
  import type { NowPlayingView, SongView } from "./api";
  import { store } from "./store.svelte";
  import { vars } from "./actions";
  import { fmtElapsed } from "./util";
  import { repeatLabel, repeatWords, toggleLoop } from "./repeat";
  import { effectsLabel, effectsTip, effectsWords, playMs } from "./effects";
  import { heardAt, keyTo, leftMs } from "./progress";
  import EffectsPanel from "./EffectsPanel.svelte";
  import KeepButton from "./KeepButton.svelte";
  import { library } from "./library.svelte";
  import { LABELS, keyId, pressStatus, refocus, type MediaKey } from "./presses";
  import Icon from "./Icon.svelte";
  import KindChip from "./KindChip.svelte";
  import VolumeSlider from "./VolumeSlider.svelte";
  import { AIM } from "./lasers";

  // Draws only the room controls `np.can` allows, plus Keep, which only touches my own library.
  // Later controls arrive as new flags in `can`, and a control here for each.
  // `song` is what a live share's player plays, if its owner shows it.
  let { np, song, ownerName, compact = false }: { np: NowPlayingView; song?: SongView; ownerName: string; compact?: boolean } = $props();
  /** What the controls name: the song, else the queue entry's title or the share's label. */
  const named = $derived(song?.title ?? np.title);

  const live = $derived(np.kind === "live");
  const repeatAim = $derived(np.entry === null ? undefined : AIM.repeat(np.entry));
  const effectsAim = $derived(np.entry === null ? undefined : AIM.effects(np.entry));
  // "Your audio" already names your own live share and what it plays.
  const own = $derived(live && np.role === "owner");
  const hearing = $derived(np.can.volume && store.view?.mode.kind !== "multi");
  const uid = $derived(`${np.key.member}-${np.key.source}`);
  const looping = $derived(np.repeat.kind === "loop");
  // Everyone sees that the track plays again. Whoever may loop it has the Loop button instead of
  // the "Loop" chip; a count still shows.
  const repeatChip = $derived(np.can.repeat && looping ? "" : repeatLabel(np.repeat));
  function loop() {
    if (np.entry !== null) void store.intent({ kind: "setRepeat", id: np.entry, repeat: toggleLoop(np.repeat) });
  }
  // The song on stage is a queue row, and only my own download's row has a key, so Keep shows
  // here exactly when it shows on that row, and both share one state.
  const keepKey = $derived(np.entry === null ? null : (store.view?.queue.find((q) => q.id === np.entry)?.keepKey ?? null));
  const keep = $derived(np.entry === null ? null : library.keepFor(np.entry, keepKey));
  // The line: how far the song on stage has played, in heard time, as the room shows it. With no
  // progress (a host on AudioMosh 0.4.0, a player with no timeline) the bar keeps its plain
  // divider, and a queued track shows its length at its speed.
  const prog = $derived(store.progressFor(np.key));
  const length = $derived(prog?.lengthMs ?? (np.durationMs === null ? null : playMs(np.durationMs, np.effects)));

  const root = document.documentElement;
  let reduce = $state(root.dataset.motion === "reduce");
  $effect(() => {
    // `App` sets the motion on the root from Settings and the system.
    const motion = new MutationObserver(() => (reduce = root.dataset.motion === "reduce"));
    motion.observe(root, { attributes: true, attributeFilter: ["data-motion"] });
    return () => motion.disconnect();
  });
  // The fill moves every frame, or once a second with reduced motion, and holds while paused.
  let now = $state(performance.now());
  $effect(() => {
    if (!prog || prog.paused) return;
    now = performance.now();
    if (reduce) {
      const t = setInterval(() => (now = performance.now()), 1000);
      return () => clearInterval(t);
    }
    let f = requestAnimationFrame(function step(t) {
      now = t;
      f = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(f);
  });
  const at = $derived(prog ? heardAt(prog, now) : null);
  const seekable = $derived(np.can.seek && !!prog);

  // Where the pointer aims on the line, 0 to 1: the bubble shows the time there, and the time on
  // the right the time left from there.
  let aim = $state<number | null>(null);
  let rail = $state<HTMLElement>();
  function aimAt(e: PointerEvent) {
    if (!rail || !prog) return;
    const r = rail.getBoundingClientRect();
    aim = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
  }
  // The slider's value follows the play, except while a drag holds it, and while the keyboard is
  // on it, so a screen reader is not read a new time each second. A seek moves it.
  let held = $state<number | null>(null);
  let pinned = $state<number | null>(null);
  const value = $derived(held ?? pinned ?? Math.round(at ?? 0));
  function seek(to: number) {
    if (pinned !== null) pinned = to;
    void store.seek(np.key, to);
  }
  function seekKey(e: KeyboardEvent) {
    if (at === null || length === null) return;
    const to = keyTo(e.key, at, length);
    if (to === null) return;
    e.preventDefault();
    seek(to);
  }
  const leftLabel = (ms: number) => `\u2212${fmtElapsed(leftMs(ms, length ?? 0))}`;

  const fxLabel = $derived(effectsLabel(np.effects));
  const tip = $derived(effectsTip(np.effects, looping));
  // A click pins the tip open, Escape hides it until the pointer or the focus leaves.
  let tipOpen = $state(false);
  let tipHush = $state(false);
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
  // Play and Pause are one key that shows what a press does, once the player says whether it plays.
  const stopped = $derived(song?.paused ?? prog?.paused ?? null);
  function face(k: (typeof KEYS)[number]) {
    if (k.action !== "playPause" || stopped === null) return { icon: k.icon, label: LABELS[k.action] };
    return stopped ? ({ icon: "play", label: "Play" } as const) : ({ icon: "pause", label: "Pause" } as const);
  }
  // A poll can take away the key that has the focus, as mpv takes Previous away on its first
  // track. Svelte detaches it before any teardown runs, so note which key had the focus before the
  // keys change, and give the focus after to the key now at its place, else the last key, else
  // the bar, else the stage heading when a compact bar hides. A click leaves the focus on its key
  // too, so only a focus the keyboard showed scrolls to where it goes.
  let bar: HTMLDivElement;
  const keyButtons = () => [...bar.querySelectorAll<HTMLButtonElement>("[data-testid='stage-keys'] button")];
  let keyHadFocus: number | null = null;
  let keyFocusShown = false;
  $effect.pre(() => {
    void keys;
    const at = bar ? keyButtons().indexOf(document.activeElement as HTMLButtonElement) : -1;
    keyHadFocus = at < 0 ? null : at;
    keyFocusShown = at >= 0 && document.activeElement!.matches(":focus-visible");
  });
  $effect(() => {
    void keys;
    if (keyHadFocus === null || (document.activeElement !== null && document.activeElement !== document.body)) return;
    refocus(keyHadFocus, keyFocusShown, keyButtons(), bar, document.getElementById("stage-title"), () => document.activeElement);
  });
  const mine = $derived(store.press?.key === keyId(np.key) ? store.press : null);
  const waiting = $derived(store.press?.state === "waiting");
  const status = $derived(pressStatus(store.press, np.key));
</script>

<div class="bar" class:lined={!!prog} class:compact role="group" aria-label="Stage controls" tabindex="-1" bind:this={bar} data-testid="stage-bar" data-aim={AIM.stageBar}>
  {#if prog && length}
    <!-- The divider is the line. Pointer over it, or the keyboard on its slider, opens it into a
         scrubber inside the space around the divider, so nothing below moves. -->
    <div
      class="scrub"
      role="presentation"
      class:paused={prog.paused}
      class:seekable
      class:aiming={aim !== null}
      data-testid="stage-line"
      onpointermove={aimAt}
      onpointerleave={() => held === null && (aim = null)}
    >
      <span class="left num" data-testid="stage-left"><span class="sr-only">{"Time left "}</span>{leftLabel(aim === null ? (at ?? 0) : aim * length)}</span>
      <div class="rail" bind:this={rail} data-aim={AIM.seek}>
        <div class="track" aria-hidden="true">
          <span class="fill" use:vars={{ "--f": String((at ?? 0) / length) }}></span>
          <span class="aim" use:vars={{ "--p": String(aim ?? 0) }}></span>
        </div>
        {#if seekable}
          <span class="thumb" aria-hidden="true" use:vars={{ "--f": String((held ?? at ?? 0) / length) }}></span>
          <input
            type="range"
            min="0"
            max={length}
            step="1000"
            {value}
            data-testid="stage-seek"
            aria-label={`Seek, ${named}`}
            aria-valuetext={`${fmtElapsed(value)} of ${fmtElapsed(length)}`}
            oninput={(e) => {
              held = e.currentTarget.valueAsNumber;
              aim = held / length;
            }}
            onchange={(e) => {
              held = null;
              seek(e.currentTarget.valueAsNumber);
            }}
            onkeydown={seekKey}
            onfocus={() => (pinned = Math.round(at ?? 0))}
            onblur={() => (pinned = null)}
          />
        {/if}
        <span class="bubble num" aria-hidden="true" use:vars={{ "--p": String(aim ?? 0) }}>{fmtElapsed((aim ?? 0) * length)}</span>
      </div>
    </div>
  {/if}
  {#if !compact}<KindChip {live} {ownerName} />{/if}
  {#if repeatChip}
    <span class="chip repeat" data-testid="stage-repeat" data-aim={repeatAim}><Icon name="repeat" size={11} /><span aria-hidden="true">{repeatChip}</span><span class="sr-only">{repeatWords(np.repeat)}</span></span>
  {/if}
  {#if fxLabel}
    <span class="fxwrap" role="presentation" class:open={tipOpen} class:hush={tipHush} onpointerleave={() => (tipHush = false)}>
      <button
        type="button"
        class="chip effects"
        data-testid="stage-effects"
        data-aim={effectsAim}
        aria-describedby={`stage-fx-tip-${uid}`}
        onclick={() => (tipOpen = !tipOpen)}
        onkeydown={(e) => {
          if (e.key === "Escape") {
            tipHush = true;
            tipOpen = false;
          }
        }}
        onblur={() => (tipOpen = tipHush = false)}
      >
        <Icon name="sliders" size={11} /><span aria-hidden="true">{fxLabel}</span><span class="sr-only">Effects: {effectsWords(np.effects)}</span>
      </button>
      <span class="fxtip" role="tooltip" id={`stage-fx-tip-${uid}`} data-testid="stage-fx-tip">
        {#if tip.preset}<b>{tip.preset}</b>{/if}
        <span class="rows">
          {#each tip.rows as r (r.name)}
            <span>{r.name}</span><span class="num">{r.value}{#if r.note}{" "}<small>{r.note}</small>{/if}</span>
          {/each}
        </span>
      </span>
    </span>
  {/if}
  {#if song && !own}
    <!-- The card's title is the song now, so the bar keeps the share's label beside it. -->
    <span class="song trunc muted" data-testid="stage-song"><bdi>{np.title}</bdi>{" · "}<bdi>{song.title}</bdi>{#if song.artist}<span class="sr-only">{" by "}<bdi>{song.artist}</bdi></span>{/if}{#if song.paused}<span class="sr-only">{", paused"}</span>{/if}</span>
  {/if}
  {#if !prog && length !== null}
    <span class="time num muted" data-testid="stage-time"><span class="sr-only">{"Length "}</span>{fmtElapsed(length)}</span>
  {/if}
  <span class="end">
    {#if keys.length}
      <span class="keys" role="group" aria-label={`${ownerName}'s player`} data-testid="stage-keys">
        {#each keys as k (k.action)}
          {@const f = face(k)}
          <!-- aria-disabled, not disabled, so a key that waits keeps the keyboard focus. -->
          <button
            class="icon-btn key"
            class:done={mine?.state === "done" && mine.action === k.action}
            data-testid={`stage-${k.action}`}
            data-aim={AIM.key(k.action)}
            aria-label={`${f.label}, ${named}`}
            title={f.label}
            aria-disabled={waiting}
            class:busy={mine?.state === "waiting" && mine.action === k.action}
            onclick={() => void store.pressKey(np.key, k.action)}
          >
            <Icon name={mine?.state === "done" && mine.action === k.action ? "check" : f.icon} size={15} />
          </button>
        {/each}
      </span>
    {/if}
    {#if np.can.effects}
      <button class="btn btn-sm" data-testid="stage-effects-open" data-aim={effectsAim} aria-expanded={fxOpen} aria-controls={`stage-effects-panel-${uid}`} title="Speed, bass boost and reverb for everyone" onclick={() => (fxOpen = !fxOpen)}>
        <Icon name="sliders" size={14} />Effects<span class="sr-only"> for <bdi>{np.title}</bdi></span>
      </button>
    {/if}
    {#if np.can.repeat}
      <button class="btn btn-sm loop" data-testid="stage-loop" data-aim={repeatAim} aria-pressed={looping} title={looping ? "Stop looping" : "Play this track again until you turn Loop off"} onclick={loop}>
        <Icon name="repeat" size={14} />Loop<span class="sr-only"> <bdi>{np.title}</bdi></span>
      </button>
    {/if}
    {#if np.entry !== null}
      <KeepButton entry={np.entry} title={np.title} {keepKey} testid="stage-keep" errorId="stage-keep-error" />
    {/if}
    {#if np.can.skip}
      <button class="btn btn-sm" data-testid="stage-skip" data-aim={AIM.skip} onclick={() => np.entry !== null && void store.intent({ kind: "skip", id: np.entry })}>
        <Icon name="skip" size={14} />Skip<span class="sr-only"> <bdi>{np.title}</bdi></span>
      </button>
    {/if}
    {#if hearing}
      <!-- Pinned to the right end: a speaker that opens leftwards into the slider, over the bar,
           so nothing in the bar moves. -->
      <span class="volume" data-testid="stage-volume">
        <span class="vpanel"><Icon name="speaker" size={16} /><VolumeSlider member={np.key.member} source={np.key.source} label={`the stage, ${named}`} testid="stage-volume-slider" /></span>
      </span>
    {/if}
  </span>
  {#if keep?.kind === "failed"}
    <p class="keep-error" id="stage-keep-error" data-testid="stage-keep-error">Could not keep <bdi>{np.title}</bdi>: {keep.reason}</p>
  {/if}
  {#if fxOpen && np.can.effects && np.entry !== null}
    <!-- A new track on stage gets a fresh panel, so nothing meant for the last one reaches it. -->
    {#key np.entry}
      <EffectsPanel id={np.entry} effects={np.effects} title={np.title} panelId={`stage-effects-panel-${uid}`} testid="stage-fx" />
    {/key}
  {/if}
</div>
<!-- Outside the bar and its keys, so "done" is still read when the press takes the last key away
     or a compact bar hides. -->
<span class="sr-only" aria-live="polite" data-testid="stage-key-status">{status}</span>

<style>
  /* 12px padding plus a 28px small button and its border, so the bar keeps its height with no Skip. */
  .bar { position: relative; display: flex; align-items: center; gap: 12px; flex-wrap: wrap; padding-top: 12px; border-top: 1px solid var(--border); min-height: 41px; }
  /* With a progress the line takes the divider's place. */
  .bar.lined { border-top-color: transparent; }
  .bar.compact:not(:has(> :not(.end), .end > *)) { display: none; }
  .repeat, .fxwrap { flex: none; }
  .repeat, .effects { color: var(--accent-text); border-color: var(--accent); background: var(--live-soft); }
  .loop[aria-pressed="true"] { background: var(--live-soft); color: var(--accent-text); border-color: var(--accent); }
  .keep-error { flex-basis: 100%; margin: 0; font-size: 12px; color: var(--red-text); overflow-wrap: anywhere; }
  .song { flex: 1 1 160px; min-width: 0; font-size: 12px; }
  .time { font-size: 12px; }
  .end { display: flex; align-items: center; gap: 12px; margin-left: auto; min-width: 0; }
  .keys { display: flex; align-items: center; gap: 2px; }
  .key[aria-disabled="true"] { cursor: default; }
  .key[aria-disabled="true"]:not(.busy) { opacity: 0.45; }
  .key.busy { color: var(--accent-text); border-color: var(--accent); animation: waiting 1s ease-in-out infinite alternate; }
  .key.done { color: var(--green-text); }
  @keyframes waiting { to { opacity: 0.45; } }

  /* The line sits in the 28px around the divider: 15px above the bar's top and 13px into it. */
  .scrub { position: absolute; left: 0; right: 0; top: -15px; height: 28px; z-index: 2; touch-action: none; }
  /* The rail stops short of the right end, where the one time sits: the time left, or while the
     pointer aims, the time left from the pointer. */
  .rail { position: absolute; left: 0; right: 50px; top: 6px; height: 16px; }
  .track { position: absolute; left: 0; right: 0; top: 7px; height: 2px; border-radius: 1px; background: var(--border); overflow: hidden; transition: top 0.12s, height 0.12s; }
  .scrub:hover .track, .scrub:focus-within .track { top: 5px; height: 6px; border-radius: 3px; }
  /* A scaled bar, so a frame redraws one layer. Paused, it holds and greys like the Paused chip. */
  .fill { position: absolute; inset: 0; transform-origin: left center; transform: scaleX(var(--f, 0)); background: linear-gradient(90deg, var(--mood-1), var(--mood-2)); border-radius: inherit; }
  .paused .fill { background: var(--muted); }
  .aim { position: absolute; left: 0; top: 0; bottom: 0; width: calc(var(--p, 0) * 100%); background: color-mix(in srgb, var(--text) 22%, transparent); opacity: 0; }
  .left { position: absolute; right: 0; top: 8px; font-size: 11px; line-height: 12px; font-weight: 600; color: var(--muted); }
  .aiming .left { color: var(--text); }
  /* Clamped so it stays inside the card at either end. */
  .bubble { position: absolute; bottom: calc(100% + 4px); left: clamp(18px, calc(var(--p, 0) * 100%), calc(100% - 18px)); transform: translateX(-50%); padding: 2px 7px; border-radius: 6px; background: var(--text); color: var(--bg); font-size: 11px; font-weight: 600; white-space: nowrap; pointer-events: none; opacity: 0; }
  .aiming .bubble, .aiming .aim { opacity: 1; }
  .thumb { position: absolute; top: 8px; left: calc(var(--f, 0) * 100%); width: 12px; height: 12px; margin: -6px 0 0 -6px; border-radius: 50%; background: var(--text); border: 2px solid var(--accent); opacity: 0; transition: opacity 0.15s; pointer-events: none; }
  .seekable { cursor: pointer; }
  .seekable:hover .thumb, .seekable:focus-within .thumb { opacity: 1; }
  .rail input { position: absolute; left: 0; right: 0; top: -6px; bottom: -6px; width: 100%; height: calc(100% + 12px); margin: 0; opacity: 0; cursor: pointer; }
  .rail:has(input:focus-visible) { outline: 2px solid var(--focus); outline-offset: 2px; border-radius: 6px; }

  /* The effects chip, for every member, with a tip above it that lists what is on. */
  .fxwrap { position: relative; display: inline-flex; }
  .effects { font-family: inherit; cursor: default; }
  .effects:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .fxtip { position: absolute; left: 0; bottom: calc(100% + 8px); z-index: 4; min-width: 168px; padding: 8px 10px; border-radius: 8px; background: var(--text); color: var(--bg); font-size: 12px; line-height: 1.35; white-space: nowrap; box-shadow: 0 8px 24px rgba(0, 0, 0, 0.3); opacity: 0; pointer-events: none; transform: translateY(2px); transition: opacity 0.12s, transform 0.12s; }
  .fxtip::after { content: ""; position: absolute; left: 14px; top: 100%; border: 6px solid transparent; border-top-color: var(--text); }
  .fxtip b { display: block; font-weight: 700; margin-bottom: 4px; }
  .rows { display: grid; grid-template-columns: auto auto; column-gap: 14px; row-gap: 2px; }
  .rows > span:nth-child(odd) { opacity: 0.72; }
  .rows > span:nth-child(even) { font-weight: 600; }
  .rows small { font-weight: 500; opacity: 0.72; }
  .fxwrap:hover .fxtip, .fxwrap:focus-within .fxtip, .fxwrap.open .fxtip { opacity: 1; transform: none; pointer-events: auto; }
  .fxwrap.hush .fxtip { opacity: 0; pointer-events: none; }

  /* The volume, pinned to the right end of the bar. */
  .volume { position: relative; flex: none; width: 30px; height: 30px; }
  .vpanel { position: absolute; right: 0; top: 0; height: 30px; width: 30px; box-sizing: border-box; display: flex; flex-direction: row-reverse; align-items: center; gap: 8px; padding: 0 6px; border: 1px solid transparent; border-radius: 8px; overflow: hidden; color: var(--muted); z-index: 3; transition: width 0.15s, background 0.15s, border-color 0.15s; }
  .vpanel :global(svg) { flex: none; }
  .vpanel :global(.vol) { flex: none; width: 170px; opacity: 0; transition: opacity 0.15s; }
  .volume:hover .vpanel, .volume:focus-within .vpanel { width: 214px; background: var(--surface-2); border-color: var(--border); color: var(--text); }
  .volume:hover .vpanel :global(.vol), .volume:focus-within .vpanel :global(.vol) { opacity: 1; }
</style>
