<script lang="ts">
  // The chat box at the right end of the status bar, where it stays put for everyone, and the
  // Chat button beside it: the last 50 lines, each with its alien, name, words and time. The log
  // is quiet itself: a polite live region elsewhere (the member list's) reads each new line, so
  // nothing is read twice. Escape closes the history and gives focus back to the button. There is
  // no single-key shortcut: Tab reaches the box like any other control.
  import { tick } from "svelte";
  import { store } from "./store.svelte";
  import SayBox from "./SayBox.svelte";
  import Avatar from "./Avatar.svelte";
  import Icon from "./Icon.svelte";

  const LOG_ID = "chat-history";
  let wrap: HTMLDivElement;
  let button: HTMLButtonElement;
  let log = $state<HTMLOListElement>();

  const unread = $derived(store.unread);
  const time = (at: number) => new Date(at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });

  async function toggle() {
    if (store.chatOpen) return close(true);
    store.chatOpen = true;
    store.unread = 0;
    await tick();
    log?.focus();
  }

  function close(refocus: boolean) {
    store.chatOpen = false;
    if (refocus) button.focus();
  }

  // The newest line stays in view while the history is open.
  $effect(() => {
    void store.chat.length;
    if (store.chatOpen && log) log.scrollTop = log.scrollHeight;
  });

  const outside = (t: EventTarget | null) => !(t instanceof Node && wrap.contains(t));
</script>

<svelte:window onpointerdown={(e) => { if (store.chatOpen && outside(e.target)) close(false); }} />

<div class="chatbar" data-testid="chat-bar">
  <SayBox />
  <div
    class="history-wrap"
    bind:this={wrap}
    role="presentation"
    onkeydown={(e) => {
      if (e.key === "Escape" && store.chatOpen) {
        e.preventDefault();
        e.stopPropagation();
        close(true);
      }
    }}
    onfocusout={(e) => { if (store.chatOpen && e.relatedTarget && outside(e.relatedTarget)) close(false); }}
  >
    <button
      bind:this={button}
      type="button"
      class="btn btn-sm chat"
      data-testid="chat-history"
      aria-expanded={store.chatOpen}
      aria-controls={store.chatOpen ? LOG_ID : undefined}
      aria-label={unread > 0 ? `Chat history, ${unread} new` : "Chat history"}
      onclick={() => void toggle()}
    >
      <Icon name="chat" size={14} />
      <span class="label" aria-hidden="true">Chat</span>
      {#if unread > 0}<span class="unread" aria-hidden="true" data-testid="chat-unread">{unread > 9 ? "9+" : unread}</span>{/if}
    </button>
    {#if store.chatOpen}
      <div class="panel card" data-keepout data-testid="chat-panel">
        <div class="head">
          <span class="title">Chat</span>
          <button type="button" class="icon-btn" aria-label="Close chat history" data-testid="chat-close" onclick={() => close(true)}><Icon name="close" size={14} /></button>
        </div>
        <!-- A log that scrolls has to take focus, or the keyboard cannot reach its older lines. -->
        <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
        <ol bind:this={log} id={LOG_ID} class="log" role="log" aria-live="off" aria-label="Chat history" tabindex="0" data-testid="chat-log">
          {#each store.chat as l (l.id)}
            <li class="line" class:auto={l.auto} data-testid="chat-line" data-from={l.from}>
              <Avatar avatar={l.avatar} size={20} />
              <span class="body"><b class="who">{l.name}</b> <span class="words">{l.text}</span></span>
              <time class="at" datetime={new Date(l.at).toISOString()}>{time(l.at)}</time>
            </li>
          {/each}
        </ol>
        {#if store.chat.length === 0}<p class="empty" data-testid="chat-empty">Nothing said yet. Words and reactions from your room show up here.</p>{/if}
      </div>
    {/if}
  </div>
</div>

<style>
  /* It takes the space the stats leave and keeps its contents at the right end; narrow, it shrinks
     first, then wraps to a row of its own. */
  .chatbar { display: flex; align-items: center; justify-content: flex-end; gap: 6px; flex: 1 1 0; min-width: 340px; }
  .history-wrap { position: relative; flex: none; display: flex; }
  .chat { gap: 5px; padding: 0 9px; color: var(--text); }
  .chat[aria-expanded="true"] { border-color: var(--accent); }
  .unread {
    min-width: 16px; padding: 0 4px; border-radius: 999px; font-size: 11px; line-height: 16px; text-align: center;
    background: var(--accent-strong); color: #fff;
  }
  @media (max-width: 560px) { .label { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; } }
  .panel {
    position: absolute; z-index: 40; right: 0; bottom: calc(100% + 6px);
    display: flex; flex-direction: column; gap: 4px; width: 340px; max-width: calc(100vw - 24px); padding: 6px;
    box-shadow: var(--shadow); color: var(--text); font-size: 13px;
  }
  .head { display: flex; align-items: center; justify-content: space-between; padding: 0 2px 0 6px; }
  .title { font-weight: 600; }
  .log {
    list-style: none; margin: 0; padding: 0; max-height: min(360px, 50vh); overflow-y: auto;
    display: flex; flex-direction: column; gap: 2px;
  }
  .log:focus-visible { outline: 2px solid var(--focus); outline-offset: 2px; }
  .line { display: flex; align-items: center; gap: 8px; min-height: 28px; padding: 3px 6px; border-radius: var(--radius-sm); }
  .line:hover { background: var(--surface-2); }
  .body { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .who { font-weight: 600; unicode-bidi: isolate; }
  .words { unicode-bidi: isolate; }
  .auto .words { font-style: italic; }
  .at { flex: none; font-size: 11px; color: var(--muted); }
  .empty { margin: 0; padding: 8px 6px; font-size: 12px; color: var(--muted); }
</style>
