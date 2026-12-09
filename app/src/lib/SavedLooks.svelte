<script lang="ts">
  // The three saved looks: wear one in a click, keep the look you are wearing in a place, rename it
  // or delete it. Every change saves at once through the settings. A name is text a person typed,
  // so it is only ever shown as text. `compact` is the wear-only version for a menu.
  import { tick } from "svelte";
  import { DEFAULT_AVATAR } from "./avatar";
  import Avatar from "./Avatar.svelte";
  import { decode, encode } from "./look";
  import { decode as decodeSaucer, encode as encodeSaucer, safeSaucer } from "./saucer";
  import { cleanName, defaultName, emptyLabel, isWorn, keep, keepLabel, limitName, moreLabel, remove, rename, wearLabel, wearPatch } from "./savedLooks";
  import { SAVED_LOOK_COUNT, type SavedLook } from "./settings";
  import { store } from "./store.svelte";

  interface Props {
    /** Wear only: 32 px thumbnails, no More button, and an empty place is a disabled button. */
    compact?: boolean;
    /** Where what happened is said to screen readers. Without it, this component says it itself. */
    say?: (text: string) => void;
    /** Called once a saved look is worn. */
    onwear?: () => void;
  }
  let { compact = false, say, onwear }: Props = $props();

  type Menu = { i: number; mode: "menu" | "replace" | "rename" | "delete" };
  let menu = $state<Menu | null>(null);
  let draft = $state("");
  let said = $state("");
  let root: HTMLElement | undefined;

  const slots = $derived(store.settings.savedLooks);
  /** What is being worn: the alien's 19 bytes, and the saucer's 13 unless it is the alien's own. */
  const worn = $derived({
    look: encode(decode(store.settings.look, store.settings.avatar)),
    saucerLook: store.settings.saucer ? encodeSaucer(decodeSaucer(store.settings.saucerLook, safeSaucer(store.settings.saucer, store.settings.avatar))) : null,
  });
  const thumb = $derived(compact ? 32 : 40);
  const draftName = $derived(cleanName(draft));

  const tell = (text: string) => (say ? say(text) : (said = text));
  const find = (id: string) => root?.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  async function focusOn(id: string) {
    await tick();
    find(id)?.focus();
  }
  async function saveSlots(next: typeof slots, text: string, focus?: string) {
    if ((await store.saveSettings({ savedLooks: next })) === null) tell(text);
    if (focus) void focusOn(focus);
  }

  async function wear(i: number) {
    const slot = slots[i];
    if (!slot) return;
    if ((await store.saveSettings(wearPatch(slot))) === null) {
      tell(`Wearing ${slot.name}`);
      onwear?.();
    }
  }

  function open(i: number, mode: Menu["mode"], focus: string) {
    menu = { i, mode };
    if (mode === "rename") draft = slots[i]?.name ?? "";
    void focusOn(focus).then(() => mode === "rename" && (find(focus) as HTMLInputElement | null)?.select());
  }
  function close(focusMore = true) {
    const i = menu?.i;
    menu = null;
    if (focusMore && i !== undefined) void focusOn(`saved-look-more-${i}`);
  }
  const toggleMore = (i: number) => (menu?.i === i ? close(false) : open(i, "menu", "saved-look-replace"));

  function keepHere(i: number, text: (name: string) => string) {
    const next = keep(slots, i, worn);
    menu = null;
    void saveSlots(next, text(next[i]?.name ?? ""), `saved-look-${i}`);
  }
  function commitRename(i: number) {
    const next = rename(slots, i, draft);
    if (!next) return;
    menu = null;
    void saveSlots(next, `Renamed to ${next[i]?.name}`, `saved-look-${i}`);
  }
  function commitDelete(i: number) {
    const name = slots[i]?.name;
    menu = null;
    void saveSlots(remove(slots, i), `Deleted ${name}`, `saved-look-${i}`);
  }

  /** A click outside the open place closes its menu. The path is read from the event, since the
   * button that was clicked may already have left the page. It finds the place by its index, which
   * the page holds before the click that opened the menu, so that click never closes it. */
  function outside(e: MouseEvent) {
    const at = menu?.i;
    if (at !== undefined && !e.composedPath().some((n) => n instanceof HTMLElement && n.dataset.slot === String(at))) menu = null;
  }

  /** Up and Down walk a menu's items. */
  function walk(e: KeyboardEvent) {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    const items = [...(e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>('[role="menuitem"]')];
    const at = items.indexOf(document.activeElement as HTMLElement);
    if (at < 0) return;
    e.preventDefault();
    items[(at + (e.key === "ArrowDown" ? 1 : -1) + items.length) % items.length].focus();
  }
</script>

<!-- Escape closes the menu, not the dialog around it. -->
<svelte:window
  onclick={outside}
  onkeydown={(e) => { if (e.key === "Escape" && menu) { e.preventDefault(); e.stopPropagation(); close(); } }}
/>

<div class="slots" class:compact bind:this={root} role="group" aria-label="Saved looks">
  {#each { length: SAVED_LOOK_COUNT } as _, i (i)}
    {@const slot = slots[i] as SavedLook | null}
    {@const here = menu?.i === i}
    <div class="slot-wrap" data-slot={i}>
      {#if slot}
        {@const on = isWorn(slot, worn)}
        <button type="button" class="slot" class:wearing={on} data-testid="saved-look-{i}" aria-label={wearLabel(i, slot, on)} onclick={() => wear(i)}>
          <Avatar look={decode(slot.look, DEFAULT_AVATAR)} size={thumb} />
          <span class="text"><span class="nm">{slot.name}</span>{#if !compact}<span class="st">{on ? "Wearing" : `Look ${i + 1}`}</span>{/if}</span>
        </button>
        {#if !compact}
          <button type="button" class="icon-btn more" data-testid="saved-look-more-{i}" aria-label={moreLabel(i)} aria-haspopup="true" aria-expanded={here} onclick={() => toggleMore(i)}>⋯</button>
          {#if here && menu}
            {#if menu.mode === "replace"}
              <div class="menu" role="dialog" aria-label="Replace saved look {i + 1}">
                <p>Replace “{slot.name}” with the look you're wearing?</p>
                <div class="row">
                  <button type="button" class="btn btn-sm btn-primary" data-testid="saved-look-replace-yes" onclick={() => keepHere(i, (n) => `Saved over ${n}`)}>Replace</button>
                  <button type="button" class="btn btn-sm" data-testid="saved-look-cancel" onclick={() => close()}>Cancel</button>
                </div>
              </div>
            {:else if menu.mode === "delete"}
              <div class="menu" role="dialog" aria-label="Delete saved look {i + 1}">
                <p>Delete “{slot.name}”? The look you're wearing stays.</p>
                <div class="row">
                  <button type="button" class="btn btn-sm btn-danger" data-testid="saved-look-delete-yes" onclick={() => commitDelete(i)}>Delete</button>
                  <button type="button" class="btn btn-sm" data-testid="saved-look-cancel" onclick={() => close()}>Cancel</button>
                </div>
              </div>
            {:else if menu.mode === "rename"}
              <div class="menu" role="dialog" aria-label="Rename saved look {i + 1}">
                <label for="saved-look-name" class="label">Name</label>
                <input
                  id="saved-look-name" class="field" data-testid="saved-look-rename-input" autocomplete="off"
                  value={draft}
                  oninput={(e) => {
                    // No `maxlength`: it counts UTF-16 units, so it would stop at 12 emoji.
                    const cut = limitName(e.currentTarget.value);
                    if (cut !== e.currentTarget.value) e.currentTarget.value = cut;
                    draft = cut;
                  }}
                  onkeydown={(e) => { if (e.key === "Enter") { e.preventDefault(); commitRename(i); } }}
                />
                <div class="row">
                  <button type="button" class="btn btn-sm btn-primary" data-testid="saved-look-rename-yes" disabled={!draftName} onclick={() => commitRename(i)}>Save</button>
                  <button type="button" class="btn btn-sm" data-testid="saved-look-cancel" onclick={() => close()}>Cancel</button>
                </div>
              </div>
            {:else}
              <div class="menu" role="menu" aria-label="Saved look {i + 1}" tabindex="-1" onkeydown={walk}>
                <button type="button" role="menuitem" data-testid="saved-look-replace" onclick={() => open(i, "replace", "saved-look-replace-yes")}>Save what I'm wearing here…</button>
                <button type="button" role="menuitem" data-testid="saved-look-rename" onclick={() => open(i, "rename", "saved-look-rename-input")}>Rename…</button>
                <button type="button" role="menuitem" data-testid="saved-look-delete" onclick={() => open(i, "delete", "saved-look-delete-yes")}>Delete…</button>
              </div>
            {/if}
          {/if}
        {/if}
      {:else if compact}
        <button type="button" class="slot empty" data-testid="saved-look-{i}" disabled aria-label={emptyLabel(i)}>
          <span class="st">Empty</span>
        </button>
      {:else}
        <button type="button" class="slot empty" data-testid="saved-look-{i}" aria-label={keepLabel(i)} onclick={() => keepHere(i, () => `Saved as ${defaultName(i)}`)}>
          + Save look
        </button>
      {/if}
    </div>
  {/each}
  {#if !say}<p class="sr-only" aria-live="polite" data-testid="saved-look-said">{said}</p>{/if}
</div>

<style>
  .slots { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 6px; }
  .slot-wrap { position: relative; min-width: 0; }
  .slot {
    display: grid; grid-template-columns: auto minmax(0, 1fr); align-items: center; gap: 8px;
    width: 100%; min-height: 56px; padding: 6px 28px 6px 8px; text-align: left;
    background: var(--field); border: 1px solid var(--hairline); border-radius: var(--radius-sm);
  }
  .slot:hover:not(:disabled) { border-color: var(--accent); }
  .slot.wearing { border-color: var(--accent); box-shadow: inset 0 0 0 1px var(--accent); }
  .slot.empty { grid-template-columns: 1fr; justify-items: center; border-style: dashed; padding: 6px 8px; color: var(--muted); }
  .text { display: grid; min-width: 0; }
  .nm { font-weight: 600; font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .st { font-size: 11px; color: var(--muted); }
  .more { position: absolute; right: 3px; top: 3px; width: 22px; height: 22px; font-size: 14px; line-height: 1; }

  /* The wear-only version: a row of small buttons for a menu. */
  .compact .slot { min-height: 0; padding: 4px 8px 4px 4px; }
  .compact .slot:disabled { opacity: 0.55; }

  .menu {
    position: absolute; z-index: 20; right: 0; top: calc(100% + 4px); min-width: 190px; padding: 6px;
    display: flex; flex-direction: column; gap: 2px;
    background: var(--surface); border: 1px solid var(--border); border-radius: var(--radius-sm); box-shadow: var(--shadow);
  }
  .menu button[role="menuitem"] { text-align: left; padding: 6px 8px; border: 0; border-radius: 6px; background: transparent; color: var(--text); font-size: 12.5px; }
  .menu button[role="menuitem"]:hover, .menu button[role="menuitem"]:focus-visible { background: var(--control); }
  .menu p { margin: 2px 6px 6px; font-size: 12px; color: var(--muted); }
  .menu .label { margin: 2px 6px 0; font-size: 12px; color: var(--muted); font-weight: 600; }
  .menu .field { margin: 2px 4px 4px; padding: 5px 7px; background: var(--field); border: 1px solid var(--hairline); border-radius: 6px; font-size: 12.5px; }
  .menu .row { display: flex; gap: 4px; padding: 0 4px 2px; }
</style>
