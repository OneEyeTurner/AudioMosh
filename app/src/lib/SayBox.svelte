<script lang="ts">
  // What you type for your alien to say, and the reactions it can pop. It sits in the status bar
  // (ChatBar), in one row, and what it has to say about the words (the count, what the store
  // refuses) opens upward over the bar. The store keeps the host's limits, so it never sends what
  // the host would drop, and says how long to wait instead. Beside the input, a chip shows the
  // feeling the words will carry: a guess from what you type ("auto"), or the one you picked from
  // its menu, which holds until the words are sent.
  import { store } from "./store.svelte";
  import { MAX_WORDS, clean, graphemes, type ReactionName } from "./bubbles";
  import ReactionPicker from "./ReactionPicker.svelte";
  import FeelGlyph from "./FeelGlyph.svelte";
  import { FEELINGS, feelingInfo, guess, type FeelingName } from "./feelings";
  import { radioKeys } from "./radio";
  import { tick } from "svelte";

  let text = $state("");
  let picking = $state(false);
  let trigger: HTMLButtonElement;
  let wrap: HTMLSpanElement;
  // The picker's id, for the React button's `aria-controls`. There is one say box.
  const PICKER_ID = "reaction-picker";
  const count = $derived(graphemes(clean(text)));
  const over = $derived(count > MAX_WORDS);

  // The feeling the words carry: the pick while one holds, else the guess. It runs here only: the
  // feeling travels with the words, so no other app guesses.
  let picked = $state<FeelingName | null>(null);
  const feeling = $derived(picked ?? guess(text));
  const info = $derived(feelingInfo(feeling));
  let menuOpen = $state(false);
  let chip: HTMLButtonElement;
  let menu = $state<HTMLDivElement>();
  let menuAt = $state<{ left: number; top?: number; bottom?: number }>({ left: 0 });
  const MENU_ID = "feeling-menu";

  async function send(e: SubmitEvent) {
    e.preventDefault();
    if (await store.say(text, feeling)) {
      text = "";
      picked = null;
    }
  }

  async function openMenu() {
    const r = chip.getBoundingClientRect();
    // Above the chip when the menu (about 290 px) fits there, else below it.
    const left = Math.max(8, Math.min(r.left, innerWidth - 240));
    menuAt = r.top >= 300 ? { left, bottom: innerHeight - r.top + 8 } : { left, top: r.bottom + 8 };
    menuOpen = true;
    await tick();
    menu?.querySelector<HTMLElement>('[role="radio"][aria-checked="true"]')?.focus();
  }

  function closeMenu(refocus: boolean) {
    menuOpen = false;
    if (refocus) chip.focus();
  }

  function onMenuKeys(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      return closeMenu(true);
    }
    const choose = e.key === " " || e.key === "Enter";
    if (menu) radioKeys(e, menu, (i) => {
      picked = FEELINGS[i].name;
      if (choose) closeMenu(true);
    });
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

  // The same for the feeling menu, which also closes when the window changes under it.
  const inMenu = (t: EventTarget | null) => t instanceof Node && (menu?.contains(t) || chip.contains(t));
</script>

<svelte:window
  onpointerdown={(e) => {
    if (picking && outside(e.target)) picking = false;
    if (menuOpen && !inMenu(e.target)) menuOpen = false;
  }}
  onresize={() => (menuOpen = false)}
/>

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
  <!-- The feeling, after React; in a narrow bar only its glyph shows. -->
  <div class="feel-line">
    <button
      bind:this={chip}
      class="feel-chip"
      type="button"
      style:--hue={feeling === "plain" ? "var(--muted)" : `var(--f-${feeling})`}
      aria-haspopup="true"
      aria-expanded={menuOpen}
      aria-controls={menuOpen ? MENU_ID : undefined}
      aria-label={`Feeling: ${info.label}${picked ? "" : ", guessed from your words"}. Change it`}
      data-testid="feel-chip"
      data-feeling={feeling}
      data-auto={picked === null}
      onclick={() => (menuOpen ? closeMenu(true) : void openMenu())}
    >
      <span class="g" aria-hidden="true"><FeelGlyph {feeling} /></span>
      <span class="label">{info.label}</span>{#if picked === null}<span class="auto" aria-hidden="true">auto</span>{/if}
    </button>
  </div>
  {#if menuOpen}
    <!-- A real radio group in rows: a box around the chosen row, not a circle. -->
    <div
      bind:this={menu}
      id={MENU_ID}
      class="feel-menu card"
      role="radiogroup"
      aria-labelledby="feel-menu-title"
      data-testid="feel-menu"
      style:left={`${menuAt.left}px`}
      style:top={menuAt.top === undefined ? undefined : `${menuAt.top}px`}
      style:bottom={menuAt.bottom === undefined ? undefined : `${menuAt.bottom}px`}
      tabindex="-1"
      onkeydown={onMenuKeys}
      onfocusout={(e) => { if (e.relatedTarget && !inMenu(e.relatedTarget)) menuOpen = false; }}
    >
      <span class="menu-title" id="feel-menu-title">Say it with a feeling</span>
      {#each FEELINGS as f (f.name)}
        <!-- The group's keydown handler takes the keys: arrows, Home, End, Space and Enter. -->
        <!-- svelte-ignore a11y_click_events_have_key_events -->
        <div
          class="pick row"
          role="radio"
          aria-checked={feeling === f.name}
          tabindex={feeling === f.name ? 0 : -1}
          style:--hue={f.name === "plain" ? "var(--muted)" : `var(--f-${f.name})`}
          data-testid={`feel-${f.name}`}
          onclick={() => { picked = f.name; closeMenu(true); }}
        >
          <span class="g" aria-hidden="true"><FeelGlyph feeling={f.name} /></span>
          <span>{f.label}</span>
        </div>
      {/each}
    </div>
  {/if}
  <div class="hints">
    <p id="say-hint" class="hint" class:err={over} data-testid="say-count">{#if count > MAX_WORDS - 10}{count} of {MAX_WORDS} characters{/if}</p>
    <!-- Present while empty, so a screen reader hears the reason when it comes. -->
    <p class="hint err" role="status" data-testid="say-error">{store.sayError}</p>
  </div>
</form>

<style>
  .say { position: relative; display: flex; align-items: center; gap: 6px; flex: 0 1 460px; min-width: 0; }
  .feel-chip {
    display: inline-flex; align-items: center; gap: 5px; height: 24px; padding: 0 9px 0 6px; flex: none;
    background: transparent; color: var(--text); border: 1px solid var(--hairline); border-radius: 999px; font-size: 12px;
  }
  .feel-line { flex: none; display: flex; }
  .feel-chip:hover { background: var(--control); }
  .feel-chip[aria-expanded="true"] { border-color: var(--hue); }
  .g { display: inline-grid; width: 16px; height: 16px; place-items: center; color: var(--hue); }
  .auto { color: var(--muted); font-size: 11px; }
  .feel-menu {
    position: fixed; z-index: 75; width: 232px; padding: 6px; display: flex; flex-direction: column; gap: 2px;
    box-shadow: var(--shadow);
  }
  .feel-menu:focus { outline: none; }
  .menu-title { padding: 4px 8px; font-size: 12px; color: var(--muted); }
  .row { display: flex; align-items: center; gap: 9px; padding: 6px 9px; font-size: 13px; }
  .input { flex: 1; min-width: 0; height: 30px; padding: 0 8px; font-size: 13px; }
  .send { flex: none; padding: 0 9px; }
  .react { width: 30px; padding: 0; font-size: 15px; }
  .react-wrap { position: relative; flex: none; display: flex; }
  /* Over the bar, never in it, so a long refusal does not make the bar taller. */
  .hints { position: absolute; left: 0; bottom: calc(100% + 6px); z-index: 40; display: flex; flex-direction: column; gap: 4px; pointer-events: none; }
  .hint {
    margin: 0; padding: 4px 9px; font-size: 12px; color: var(--muted);
    background: var(--surface); border: 1px solid var(--border); border-radius: var(--radius-sm); box-shadow: var(--shadow);
  }
  .hint:empty { display: none; }
  .hint[role="status"]:empty { display: block; height: 0; padding: 0; border: 0; box-shadow: none; }
  .hint.err { color: var(--red-text); }
  @media (max-width: 760px) { .feel-chip .label, .feel-chip .auto { display: none; } .feel-chip { padding: 0 6px; } }
</style>
