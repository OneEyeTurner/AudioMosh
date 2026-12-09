<script lang="ts">
  // What you type for your alien to say, and the reactions it can pop. It sits in the status bar.
  // The store keeps the host's limits, so it never sends what the host would drop, and says how
  // long to wait instead.
  import { store } from "./store.svelte";
  import { MAX_WORDS, clean, graphemes, type ReactionName } from "./bubbles";
  import ReactionPicker from "./ReactionPicker.svelte";

  let text = $state("");
  let picking = $state(false);
  let trigger: HTMLButtonElement;
  let wrap: HTMLSpanElement;
  // The picker's id, for the React button's `aria-controls`. There is one say box.
  const PICKER_ID = "reaction-picker";
  const count = $derived(graphemes(clean(text)));
  const over = $derived(count > MAX_WORDS);

  async function send(e: SubmitEvent) {
    e.preventDefault();
    if (await store.say(text)) text = "";
  }

  async function pick(r: ReactionName) {
    picking = false;
    trigger.focus();
    await store.react(r);
  }

  function close() {
    picking = false;
    trigger.focus();
  }

  // A click elsewhere, or focus moving out, closes the picker and leaves focus where it went.
  // Focus leaving for nowhere is WebKit on macOS, which unfocuses on a click rather than focusing
  // the button clicked: the window's pointerdown decides those, so clicking React still closes.
  function outside(t: EventTarget | null) {
    return !(t instanceof Node && wrap.contains(t));
  }

  function left(e: FocusEvent) {
    if (picking && e.relatedTarget && outside(e.relatedTarget)) picking = false;
  }
</script>

<svelte:window onpointerdown={(e) => { if (picking && outside(e.target)) picking = false; }} />

<form class="say" data-testid="say-box" onsubmit={send}>
  <input
    class="input"
    type="text"
    bind:value={text}
    placeholder="Say something"
    aria-label="Say something as your alien"
    aria-describedby="say-hint"
    aria-invalid={over}
    autocomplete="off"
    spellcheck="false"
    enterkeyhint="send"
    data-testid="say-input"
    oninput={() => (store.sayError = "")}
  />
  <button class="btn btn-sm send" type="submit" data-testid="say-send" disabled={!text.trim() || over}>Say</button>
  <span class="react-wrap" bind:this={wrap} onfocusout={left}>
    <button
      bind:this={trigger}
      class="btn btn-sm react"
      type="button"
      aria-label="React"
      aria-expanded={picking}
      aria-controls={picking ? PICKER_ID : undefined}
      title="React"
      data-testid="react-open"
      onclick={() => (picking ? close() : (picking = true))}
    ><span aria-hidden="true">👽</span></button>
    {#if picking}<ReactionPicker id={PICKER_ID} onpick={pick} onclose={close} />{/if}
  </span>
  <p id="say-hint" class="hint" class:err={over} data-testid="say-count">{#if count > MAX_WORDS - 10}{count} of {MAX_WORDS} characters{/if}</p>
  <!-- Present while empty, so a screen reader hears the reason when it comes. -->
  <p class="hint err" role="status" data-testid="say-error">{store.sayError}</p>
</form>

<style>
  .say { position: relative; display: flex; flex-wrap: wrap; align-items: center; gap: 6px; }
  /* The picker opens upward: the box sits at the bottom edge of the window. */
  .react-wrap :global(.picker) { top: auto; bottom: calc(100% + 6px); }
  .input { flex: 1; min-width: 0; height: 30px; padding: 0 8px; font-size: 13px; }
  .send { padding: 0 9px; }
  .react { width: 30px; padding: 0; font-size: 15px; }
  .react-wrap { position: relative; display: flex; }
  .hint { flex-basis: 100%; min-height: 0; font-size: 12px; color: var(--muted); }
  .hint:empty { display: none; }
  .hint[role="status"]:empty { display: block; height: 0; }
  .hint.err { color: var(--red-text); }
</style>
