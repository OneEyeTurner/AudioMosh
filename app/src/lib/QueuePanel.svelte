<script lang="ts">
  import { store } from "./store.svelte";
  import { findMember, fmtDuration } from "./util";
  import type { QueueView, Repeat } from "./api";
  import { canAddPlay, oneFewer, oneMore, repeatLabel, repeatWords, toggleLoop } from "./repeat";
  import Icon from "./Icon.svelte";
  import LinkBox from "./LinkBox.svelte";

  const v = $derived(store.view!);
  const live = $derived(v.mode.kind === "queue");
  let title: HTMLHeadingElement;

  const setRepeat = (q: QueueView, repeat: Repeat) => void store.intent({ kind: "setRepeat", id: q.id, repeat });
  // "One play fewer" goes away when the entry is back to one play, with focus in it, so focus
  // moves to its "Play again" once the room says so.
  let refocus: number | null = null;
  function fewer(q: QueueView) {
    const next = oneFewer(q.repeat);
    if (next.kind === "off") refocus = q.id;
    setRepeat(q, next);
  }
  $effect(() => {
    const id = refocus;
    if (id === null || v.queue.find((e) => e.id === id)?.repeat.kind === "times") return;
    refocus = null;
    if (document.activeElement === null || document.activeElement === document.body) document.querySelector<HTMLElement>(`[data-testid="queue-again-${id}"]`)?.focus();
  });

  function remove(id: number) {
    void store.intent({ kind: "removeQueued", id });
    title.focus(); // the removed button is gone, and Add files is disabled while files are added
  }
</script>

<section class="card panel" data-testid="queue-panel" aria-labelledby="queue-title">
  <div class="head">
    <h2 class="card-title" id="queue-title" tabindex="-1" bind:this={title}>Queue{#if v.queue.length}<span class="sr-only">, {v.queue.length === 1 ? "1 track" : `${v.queue.length} tracks`}</span><span class="count num" data-testid="queue-count" aria-hidden="true">{v.queue.length}</span>{/if}</h2>
    <div class="actions">
      <button class="btn btn-sm" data-testid="queue-skip" disabled={!live || !v.queue.length} onclick={() => void store.intent({ kind: "skip", id: v.queue[0].id })}><Icon name="skip" size={14} />Skip</button>
      <button class="btn btn-sm btn-primary" data-testid="queue-add" disabled={store.adding} onclick={() => void store.addFiles()}>
        {#if store.adding}<span class="spinner"></span>Adding{:else}<Icon name="plus" size={14} />Add files{/if}
      </button>
    </div>
  </div>
  <LinkBox />
  {#if !live}
    <p class="muted">{v.queue.length ? "These tracks play when the room is in Queue mode." : "Queue mode plays friends' songs in turn. Add files now and they wait for it."}</p>
  {/if}
  {#if v.queue.length}
    <ol class="queue" aria-label="Queued tracks">
      {#each v.queue as q, i (q.id)}
        {@const owner = findMember(v, q.owner)}
        {@const current = live && i === 0}
        <li class:current data-testid={`queue-entry-${q.id}`} aria-current={current ? "true" : undefined}>
          <span class="n num" aria-hidden="true">{i + 1}</span>
          <span class="text">
            <span class="title trunc"><bdi>{q.title}</bdi>{#if q.repeat.kind !== "off"}<span class="sr-only">, {repeatWords(q.repeat)}</span>{/if}</span>
            <span class="owner muted trunc"><bdi>{owner?.name ?? "A member who left"}</bdi>{#if q.owner === v.me}{" (you)"}{/if}</span>
          </span>
          {#if current}<span class="chip chip-you" data-testid="queue-current">On stage</span>{/if}
          {#if q.repeat.kind !== "off"}<span class="chip rep" data-testid={`queue-repeat-${q.id}`} aria-hidden="true"><Icon name="repeat" size={11} />{repeatLabel(q.repeat)}</span>{/if}
          <span class="num muted dur">{fmtDuration(q.durationMs)}</span>
          {#if q.owner === v.me || v.me === v.host}
            <span class="tools" role="group" aria-label={`Repeat ${q.title}`}>
              {#if q.repeat.kind === "times"}
                <button class="icon-btn" data-testid={`queue-fewer-${q.id}`} aria-label={`Play ${q.title} one time fewer`} title="One play fewer" onclick={() => fewer(q)}><Icon name="minus" /></button>
              {/if}
              <button class="icon-btn" data-testid={`queue-again-${q.id}`} aria-label={`Play ${q.title} again`} title="Play again" disabled={!canAddPlay(q.repeat)} onclick={() => setRepeat(q, oneMore(q.repeat))}><Icon name="plus" /></button>
              <button class="icon-btn" data-testid={`queue-loop-${q.id}`} aria-label={`Loop ${q.title}`} aria-pressed={q.repeat.kind === "loop"} title="Loop until turned off" onclick={() => setRepeat(q, toggleLoop(q.repeat))}><Icon name="repeat" /></button>
              <button class="icon-btn" data-testid={`queue-remove-${q.id}`} aria-label={`Remove ${q.title} from the queue`} title="Remove" onclick={() => remove(q.id)}><Icon name="trash" /></button>
            </span>
          {:else}
            <span class="icon-btn spacer" aria-hidden="true"></span>
          {/if}
        </li>
      {/each}
    </ol>
  {:else}
    <div class="empty" data-testid="queue-empty">
      <Icon name="file" size={22} />
      <p>The queue is empty.</p>
      <p class="muted">Press Add files, drop audio files anywhere on this window, or paste a link above. WAV, FLAC, MP3, Ogg Vorbis and AAC .m4a work.</p>
    </div>
  {/if}
</section>

<style>
  .panel { padding: 14px 18px; display: flex; flex-direction: column; gap: 10px; }
  .head { display: flex; align-items: center; justify-content: space-between; gap: 10px; flex-wrap: wrap; }
  .actions { display: flex; gap: 8px; margin-left: auto; }
  .count { margin-left: 8px; padding: 0 7px; border-radius: 999px; background: var(--surface-2); border: 1px solid var(--border); letter-spacing: 0; }
  .queue { display: flex; flex-direction: column; gap: 4px; max-height: min(50vh, 460px); overflow: auto; }
  .queue li { display: flex; align-items: center; gap: 10px; padding: 6px 8px; border-radius: 8px; position: relative; }
  .queue li.current { background: var(--live-soft); }
  .queue li.current::before { content: ""; position: absolute; left: 0; top: 6px; bottom: 6px; width: 3px; border-radius: 2px; background: var(--live); }
  .n { color: var(--muted); width: 2ch; text-align: right; flex: none; }
  .text { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .title { font-weight: 500; }
  .owner { font-size: 12px; }
  .dur { font-size: 13px; flex: none; }
  .spacer { visibility: hidden; flex: none; }
  .tools { display: flex; align-items: center; gap: 2px; flex: none; }
  .rep { flex: none; color: var(--accent-text); border-color: var(--accent); background: var(--live-soft); }
  .empty { display: flex; flex-direction: column; align-items: center; gap: 4px; padding: 22px 12px; text-align: center; color: var(--muted); border: 1px dashed var(--border); border-radius: var(--radius-sm); }
  .empty p:first-of-type { color: var(--text); font-weight: 500; }
  .empty p { max-width: 46ch; }
</style>
