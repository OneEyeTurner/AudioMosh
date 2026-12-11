<script lang="ts">
  import { store } from "./store.svelte";
  import { QUEUE_SOURCE, findMember, fmtDuration } from "./util";
  import type { QueueView, Repeat } from "./api";
  import { canAddPlay, canDropPlay, oneFewer, oneMore, pressBase, repeatLabel, repeatWords, toggleLoop, type Pressed } from "./repeat";
  import { myQueueOnStage, panelNote, panelTracks, playingTracks } from "./spotlight";
  import { effectsLabel, effectsWords, playMs } from "./effects";
  import EffectsPanel from "./EffectsPanel.svelte";
  import Icon from "./Icon.svelte";
  import JoinButton from "./JoinButton.svelte";
  import LinkBox from "./LinkBox.svelte";
  import LibraryButton from "./LibraryButton.svelte";
  import { pop } from "./popovers.svelte";
  import KeepButton from "./KeepButton.svelte";
  import { library } from "./library.svelte";
  import { AIM } from "./lasers";
  import { Reorder } from "./reorder.svelte";
  import { MOVE_SINCE, pinned, targets as moveTargets } from "./reorder";

  const v = $derived(store.view!);
  const live = $derived(v.mode.kind === "queue");
  // In Open mode each member's queue is their own and plays while it holds the stage.
  const openMode = $derived(v.mode.kind === "open");
  const multi = $derived(v.mode.kind === "multi");
  const tracks = $derived(panelTracks(v));
  const note = $derived(panelNote(v));
  const playing = $derived(playingTracks(v));
  const playingHere = $derived(tracks.find((q) => playing.includes(q.id))?.id ?? null);
  const myTurn = $derived(myQueueOnStage(v));
  const label = $derived(live ? "Queue" : "Your queue");
  const open = $derived(pop.open === "queue");
  const hostTakesMove = $derived(v.hostSpeaks >= MOVE_SINCE);
  const pinnedIds = $derived(pinned(v));
  const reorder = new Reorder(() => ({
    list: tracks,
    queue: v.queue,
    targets: (id) => moveTargets(tracks, id, v.me, v.host, pinnedIds),
    refusals: store.refusals,
    title: (id) => v.queue.find((e) => e.id === id)?.title ?? "that song",
    send: (id, to) => void store.intent({ kind: "moveQueued", id, to }),
  }));
  const shown = $derived(reorder.order(tracks));
  let listEl = $state<HTMLOListElement>();
  let title = $state<HTMLHeadingElement>();

  // A press builds on an earlier press the room has not shown yet (see `pressBase`).
  const pressed = new Map<number, Pressed>();
  function press(q: QueueView, allowed: (r: Repeat) => boolean, step: (r: Repeat) => Repeat) {
    const now = Date.now();
    const base = pressBase(q.repeat, pressed.get(q.id), now);
    if (!allowed(base)) return;
    const repeat = step(base);
    pressed.set(q.id, { repeat, at: now });
    void store.intent({ kind: "setRepeat", id: q.id, repeat });
  }

  /** The entry whose effects panel is open. One at a time. */
  let fxFor = $state<number | null>(null);
  $effect(() => {
    if (fxFor !== null && !v.queue.some((e) => e.id === fxFor && (e.owner === v.me || v.me === v.host))) fxFor = null;
  });

  $effect(() => {
    const queued = new Set(v.queue.map((e) => e.id));
    library.forget(Object.keys(library.keepFailed).map(Number).filter((id) => !queued.has(id)));
  });

  function remove(id: number) {
    void store.intent({ kind: "removeQueued", id });
    title?.focus(); // the removed button is gone, and Add files is disabled while files are added
  }
</script>

<section class="qwrap pane" data-aim={AIM.queue} aria-label={label} use:pop.box={"queue"} onfocusout={pop.onfocusout}>
  <div class="qbar">
    <LinkBox />
    <button class="btn qadd" data-testid="queue-add" disabled={store.adding} onclick={() => void store.addFiles()}>
      {#if store.adding}<span class="spinner"></span><span class="lbl">Adding</span>{:else}<Icon name="plus" size={15} /><span class="lbl">Add files</span>{/if}
    </button>
    <span class="qlib"><LibraryButton icon /></span>
    <button class="btn qtoggle" data-pop data-testid="queue-toggle" aria-expanded={open} aria-controls="queue-list" onclick={() => pop.toggle("queue")}>
      {label}{#if tracks.length}<span class="sr-only">, {tracks.length === 1 ? "1 track" : `${tracks.length} tracks`}</span><span class="count num" data-testid="queue-count" aria-hidden="true">{tracks.length}</span>{/if}<span class="chev"><Icon name="chevron" size={14} /></span>
    </button>
  </div>
  {#if open}
    <div class="panel card" id="queue-list" data-testid="queue-panel" role="region" aria-labelledby="queue-title">
      <div class="head">
        <h2 class="card-title" id="queue-title" tabindex="-1" bind:this={title}>{label}</h2>
        <div class="actions">
          {#if openMode && tracks.length}
            <button class="btn btn-sm" data-testid="queue-take-stage" aria-label={myTurn ? "Your queue is on stage" : "Take the stage with your queue"} disabled={myTurn} onclick={() => void store.takeStage(v.me, QUEUE_SOURCE)}><Icon name="stage" size={14} />{myTurn ? "On stage" : "Take the stage"}</button>
          {/if}
          {#if multi && tracks.length}<JoinButton member={v.me} source={QUEUE_SOURCE} label="your queue" testid="queue-join" />{/if}
          <button class="btn btn-sm" data-testid="queue-skip" data-aim={AIM.skip} disabled={playingHere === null} onclick={() => { if (playingHere !== null) void store.intent({ kind: "skip", id: playingHere }); }}><Icon name="skip" size={14} />Skip</button>
        </div>
      </div>
      {#if note}
        <p class="muted" data-testid="queue-note">{note}</p>
      {/if}
      {#if tracks.length}
        {#if hostTakesMove}
          <span class="sr-only" id="queue-help">Space picks it up, the arrow keys move it, Space puts it down, Escape puts it back</span>
          <div class="sr-only" aria-live="assertive" aria-atomic="true" data-testid="queue-said">{reorder.said}</div>
        {/if}
        <ol class="queue" aria-label="Queued tracks" bind:this={listEl}>
          {#each shown as q, i (q.id)}
            {@const owner = findMember(v, q.owner)}
            {@const current = q.id === playingHere}
            {@const keep = library.keepFor(q.id, q.keepKey)}
            {@const grip = hostTakesMove && moveTargets(tracks, q.id, v.me, v.host, pinnedIds).length > 1}
            <li class:current class:lifted={reorder.lifted === q.id} data-entry={q.id} data-testid={`queue-entry-${q.id}`} data-aim={AIM.row(q.id)} aria-current={current ? "true" : undefined}>
              {#if grip}
                <button
                  class="icon-btn grip"
                  data-testid={`queue-grip-${q.id}`}
                  aria-label={`Move ${q.title}`}
                  aria-pressed={reorder.lifted === q.id}
                  aria-describedby="queue-help"
                  title="Move"
                  onkeydown={(e) => reorder.keydown(e, q.id)}
                  onpointerdown={(e) => reorder.pointerdown(e, q.id, () => [...(listEl?.querySelectorAll<HTMLElement>("[data-entry]") ?? [])])}
                  onblur={(e) => reorder.blur(e.currentTarget, q.id)}
                ><Icon name="grip" size={14} /></button>
              {:else if hostTakesMove}
                <span class="grip gap" aria-hidden="true"></span>
              {/if}
              <span class="n num" aria-hidden="true">{i + 1}</span>
              <span class="text">
                <span class="title trunc"><bdi>{q.title}</bdi>{#if q.repeat.kind !== "off"}<span class="sr-only">, {repeatWords(q.repeat)}</span>{/if}{#if effectsLabel(q.effects)}<span class="sr-only">, {effectsWords(q.effects)}</span>{/if}</span>
                <span class="owner muted trunc"><bdi>{owner?.name ?? "A member who left"}</bdi>{#if q.owner === v.me}{" (you)"}{/if}</span>
              </span>
              {#if current}<span class="chip chip-you" data-testid="queue-current">On stage</span>{/if}
              {#if q.repeat.kind !== "off"}<span class="chip rep" data-testid={`queue-repeat-${q.id}`} data-aim={AIM.repeat(q.id)} aria-hidden="true"><Icon name="repeat" size={11} />{repeatLabel(q.repeat)}</span>{/if}
              {#if effectsLabel(q.effects)}<span class="chip rep fxchip" data-testid={`queue-effects-${q.id}`} data-aim={AIM.effects(q.id)} aria-hidden="true" title={effectsLabel(q.effects)}><Icon name="sliders" size={11} /><span class="trunc">{effectsLabel(q.effects)}</span></span>{/if}
              <span class="num muted dur">{fmtDuration(q.durationMs === null ? null : playMs(q.durationMs, q.effects))}</span>
              {#if q.owner === v.me || v.me === v.host}
                <!-- The count buttons stay put and only say when they are unavailable, so a press or a
                     play that runs the count out never drops keyboard focus. -->
                <span class="tools" role="group" aria-label={`Change ${q.title}`}>
                  <button class="icon-btn" data-testid={`queue-fewer-${q.id}`} aria-label={`Play ${q.title} one time fewer`} title="One play fewer" aria-disabled={!canDropPlay(q.repeat)} onclick={() => press(q, canDropPlay, oneFewer)}><Icon name="minus" /></button>
                  <button class="icon-btn" data-testid={`queue-again-${q.id}`} data-aim={AIM.repeat(q.id)} aria-label={`Play ${q.title} again`} title="Play again" aria-disabled={!canAddPlay(q.repeat)} onclick={() => press(q, canAddPlay, oneMore)}><Icon name="plus" /></button>
                  <button class="icon-btn" data-testid={`queue-fx-${q.id}`} data-aim={AIM.effects(q.id)} aria-label={`Effects for ${q.title}`} aria-expanded={fxFor === q.id} aria-controls={`queue-fx-panel-${q.id}`} title="Effects" onclick={() => (fxFor = fxFor === q.id ? null : q.id)}><Icon name="sliders" /></button>
                  <button class="icon-btn" data-testid={`queue-loop-${q.id}`} aria-label={`Loop ${q.title}`} aria-pressed={q.repeat.kind === "loop"} title="Loop until turned off" onclick={() => press(q, () => true, toggleLoop)}><Icon name="repeat" /></button>
                  <KeepButton entry={q.id} title={q.title} keepKey={q.keepKey} testid={`queue-keep-${q.id}`} errorId={`queue-keep-error-${q.id}`} />
                  <button class="icon-btn" data-testid={`queue-remove-${q.id}`} aria-label={`Remove ${q.title} from the queue`} title="Remove" onclick={() => remove(q.id)}><Icon name="trash" /></button>
                </span>
              {:else}
                <span class="icon-btn spacer" aria-hidden="true"></span>
              {/if}
              {#if keep?.kind === "failed"}
                <p class="keep-error" id={`queue-keep-error-${q.id}`} data-testid={`queue-keep-error-${q.id}`}>Could not keep <bdi>{q.title}</bdi>: {keep.reason}</p>
              {/if}
              {#if fxFor === q.id}
                <EffectsPanel id={q.id} effects={q.effects} title={q.title} panelId={`queue-fx-panel-${q.id}`} testid={`queue-fx-panel-${q.id}`} />
              {/if}
            </li>
          {/each}
        </ol>
      {:else}
        <div class="empty" data-testid="queue-empty">
          <Icon name="file" size={22} />
          <p>{live ? "The queue is empty." : "Your queue is empty."}</p>
          <p class="muted">Press Add files, drop audio files anywhere on this window, or paste a link above. WAV, FLAC, MP3, Ogg Vorbis and AAC .m4a work.</p>
        </div>
      {/if}
    </div>
  {/if}
</section>

<style>
  .qwrap { position: relative; }
  .qbar { display: flex; flex-wrap: wrap; align-items: flex-start; gap: 8px; padding: 8px 12px; }
  .qbar > :global(.link) { flex: 1 1 260px; min-width: 0; }
  .qbar :global(.btn), .qbar :global(.icon-btn) { min-height: 32px; }
  .qadd, .qtoggle { flex: none; }
  .qlib { flex: none; display: inline-grid; }
  .qtoggle { gap: 6px; }
  .qtoggle[aria-expanded="true"] .chev { transform: rotate(180deg); }
  .chev { display: inline-grid; transition: transform 0.12s; }
  @media (max-width: 719px) { .qadd .lbl { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; } }
  .panel { position: absolute; z-index: 20; top: calc(100% + 6px); right: 0; width: min(560px, 100%); padding: 14px 18px; display: flex; flex-direction: column; gap: 10px; box-shadow: 0 12px 32px rgb(0 0 0 / 0.35); }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
  /* Four buttons outgrow a narrow column, so they wrap, right-aligned. */
  .actions { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 6px; margin-left: auto; }
  .count { margin-left: 0; padding: 0 6px; border-radius: 999px; background: transparent; border: 1px solid var(--hairline); letter-spacing: 0; }
  .queue { display: flex; flex-direction: column; gap: 4px; max-height: min(50vh, 460px); overflow: auto; }
  .queue li { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; padding: 6px 8px; border-radius: 8px; position: relative; }
  /* A preset's name fits whole. A long custom label ends in an ellipsis; its title shows it all. */
  .fxchip { max-width: 22ch; min-width: 0; }
  .queue li.current { background: var(--live-soft); }
  .queue li.current::before { content: ""; position: absolute; left: 0; top: 6px; bottom: 6px; width: 3px; border-radius: 2px; background: var(--live); }
  .grip { width: 26px; height: 26px; flex: none; cursor: grab; touch-action: none; user-select: none; }
  .grip.gap { display: inline-block; cursor: default; }
  .grip[aria-pressed="true"] { cursor: grabbing; }
  .queue li.lifted { outline: 2px solid var(--accent); outline-offset: -2px; background: var(--live-soft); }
  .n { color: var(--muted); width: 2ch; text-align: right; flex: none; }
  /* A narrow row keeps 12 characters of its title and wraps its buttons under it, right-aligned. */
  .text { flex: 1; min-width: min(12ch, 100%); display: flex; flex-direction: column; }
  .title { font-weight: 500; }
  .owner { font-size: 12px; }
  .dur { font-size: 13px; flex: none; }
  .spacer { visibility: hidden; flex: none; }
  .tools { display: flex; align-items: center; gap: 2px; flex: none; margin-left: auto; }
  .keep-error { flex-basis: 100%; margin: -2px 0 0 calc(2ch + 10px); font-size: 12px; color: var(--red-text); overflow-wrap: anywhere; }
  .rep { flex: none; color: var(--accent-text); border-color: var(--accent); background: none; }
  .empty { display: flex; flex-direction: column; align-items: center; gap: 4px; padding: 22px 12px; text-align: center; color: var(--muted); border: 1px dashed var(--hairline); border-radius: var(--radius-sm); }
  .empty p:first-of-type { color: var(--text); font-weight: 500; }
  .empty p { max-width: 46ch; }
</style>
