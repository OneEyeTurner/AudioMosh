<script lang="ts">
  import { store } from "./store.svelte";
  import { findMember, fmtDuration } from "./util";
  import Icon from "./Icon.svelte";
  import LinkBox from "./LinkBox.svelte";

  const v = $derived(store.view!);
  const live = $derived(v.mode.kind === "queue");
  let title: HTMLHeadingElement;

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
            <span class="title trunc"><bdi>{q.title}</bdi></span>
            <span class="owner muted trunc"><bdi>{owner?.name ?? "A member who left"}</bdi>{#if q.owner === v.me}{" (you)"}{/if}</span>
          </span>
          {#if current}<span class="chip chip-you" data-testid="queue-current">On stage</span>{/if}
          <span class="num muted dur">{fmtDuration(q.durationMs)}</span>
          {#if q.owner === v.me || v.me === v.host}
            <button class="icon-btn" data-testid={`queue-remove-${q.id}`} aria-label={`Remove ${q.title} from the queue`} title="Remove" onclick={() => remove(q.id)}><Icon name="trash" /></button>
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
  .empty { display: flex; flex-direction: column; align-items: center; gap: 4px; padding: 22px 12px; text-align: center; color: var(--muted); border: 1px dashed var(--border); border-radius: var(--radius-sm); }
  .empty p:first-of-type { color: var(--text); font-weight: 500; }
  .empty p { max-width: 46ch; }
</style>
