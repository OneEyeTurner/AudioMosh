<script lang="ts">
  // Where you talk once the aliens fly: the app's own SayBox, moved from your member card to the
  // right end of the status bar, and a Chat button that opens the last 50 lines. The words still
  // pop out of the speaker's saucer; the log is for reading back, and the live region reads each
  // line out as the member list's does today. "/" puts the cursor in the box from anywhere.
  import { store } from "../../../../../app/src/lib/store.svelte";
  import SayBox from "../../../../../app/src/lib/SayBox.svelte";
  import Avatar from "../../../../../app/src/lib/Avatar.svelte";
  import { reactionInfo } from "../../../../../app/src/lib/bubbles";

  interface Line { id: number; from: number; name: string; text: string; at: string; react: boolean }
  const MAX_LINES = 50;
  let lines = $state<Line[]>([]);
  let seen = new Set<number>();
  let open = $state(false);
  let unread = $state(0);
  let button: HTMLButtonElement;
  let wrap: HTMLDivElement;
  let list = $state<HTMLOListElement>();

  const nameOf = (idx: number) => store.view?.members.find((m) => m.idx === idx)?.name ?? "Someone";
  const avatarOf = (idx: number) => store.view?.members.find((m) => m.idx === idx)?.avatar;
  const clock = () => new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

  // The board keeps only what shows now; the log keeps what was said.
  $effect(() => {
    const fresh: Line[] = [];
    for (const b of store.board.bubbles) if (!seen.has(b.id)) fresh.push({ id: b.id, from: b.from, name: nameOf(b.from), text: b.text, at: clock(), react: false });
    for (const p of store.board.pops) if (!seen.has(p.id)) fresh.push({ id: p.id, from: p.from, name: nameOf(p.from), text: `${reactionInfo(p.reaction).emoji} ${reactionInfo(p.reaction).label}`, at: clock(), react: true });
    if (!fresh.length) return;
    for (const f of fresh) seen.add(f.id);
    lines = [...lines, ...fresh].slice(-MAX_LINES);
    if (!open) unread += fresh.length;
  });
  $effect(() => {
    if (open && list) list.scrollTop = list.scrollHeight;
  });

  function toggle() {
    open = !open;
    if (open) unread = 0;
  }
  function key(e: KeyboardEvent) {
    const t = e.target as HTMLElement;
    const typing = t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement || t?.isContentEditable;
    if (e.key === "/" && !typing && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      wrap.querySelector<HTMLInputElement>("[data-testid='say-input']")?.focus();
    } else if (e.key === "Escape" && open && wrap.contains(t)) {
      open = false;
      button.focus();
    }
  }
</script>

<svelte:window onkeydown={key} />

<div class="chat" bind:this={wrap} data-testid="chat-bar">
  <button bind:this={button} class="btn btn-sm log-btn" type="button" aria-expanded={open} aria-controls={open ? "chat-log-panel" : undefined} onclick={toggle} title="Chat history">
    Chat{#if unread}<span class="badge num" aria-label={`${unread} new`}>{unread}</span>{/if}
  </button>
  <SayBox />
  {#if open}
    <section class="history card" id="chat-log-panel" aria-label="Chat history">
      <ol class="lines" id="chat-log" role="log" aria-live="off" bind:this={list}>
        {#each lines as l (l.id)}
          <li class:react={l.react}>
            {#if avatarOf(l.from)}<Avatar avatar={avatarOf(l.from)!} size={20} seed={l.from} />{/if}
            <span class="who"><bdi>{l.name}</bdi></span>
            <span class="what"><bdi>{l.text}</bdi></span>
            <time class="at muted num">{l.at}</time>
          </li>
        {:else}
          <li class="muted empty">Nothing said yet. Type below, or press / from anywhere.</li>
        {/each}
      </ol>
    </section>
  {/if}
  <!-- Moved from the member list: what the aliens say, read out politely and a little at a time. -->
  <p class="sr-only" aria-live="polite">{store.bubbleSaid}</p>
</div>

<style>
  .chat { position: relative; margin-left: auto; display: flex; align-items: center; gap: 6px; width: min(340px, 100%); }
  .chat :global(.say) { margin-top: 0; flex: 1; flex-wrap: nowrap; }
  .chat :global(.say .input) { height: 26px; min-height: 26px; font-size: 12.5px; }
  .chat :global(.say .btn-sm) { min-height: 26px; }
  .chat :global(.say .react) { width: 26px; height: 26px; }
  /* At the bottom of the window the hints and the picker open upwards. */
  .chat :global(.say .hint) { position: absolute; right: 0; bottom: calc(100% + 8px); padding: 3px 8px; border-radius: 8px; background: var(--surface); border: 1px solid var(--border); }
  .chat :global(.say .hint:empty) { display: none; }
  .chat :global(.picker) { top: auto; bottom: calc(100% + 8px); }
  .log-btn { position: relative; min-height: 26px; padding: 0 9px; font-size: 12.5px; }
  .badge { margin-left: 2px; padding: 0 5px; border-radius: 999px; font-size: 10.5px; line-height: 15px; color: #fff; background: var(--accent-strong); }
  .history {
    position: absolute; right: 0; bottom: calc(100% + 10px); z-index: 40; width: min(360px, calc(100vw - 24px));
    padding: 8px; box-shadow: var(--shadow); color: var(--text);
  }
  .lines { max-height: 260px; overflow: auto; display: flex; flex-direction: column; gap: 6px; font-size: 13px; }
  .lines li { display: grid; grid-template-columns: 20px auto 1fr auto; align-items: center; gap: 6px; }
  .who { font-weight: 600; max-width: 110px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .what { min-width: 0; overflow-wrap: anywhere; }
  .react .what { color: var(--muted); }
  .at { font-size: 11px; }
  .empty { display: block !important; padding: 6px; }
</style>
