<script lang="ts">
  import { store } from "./store.svelte";
  import { DISCORD_WARNING } from "./discord";
  import Icon from "./Icon.svelte";

  let { describedBy }: { describedBy: string } = $props();

  const words = $derived(store.discordWarning && DISCORD_WARNING[store.discordWarning]);
  let box = $state<HTMLElement>();
  let pinned = $state(false);
  let dismissed = $state(false);

  const within = (t: EventTarget | null) => t instanceof Node && !!box?.contains(t);
  function toggle() {
    pinned = !pinned;
    dismissed = !pinned;
  }
  function escape() {
    pinned = false;
    dismissed = true;
  }

  // Closing by keyboard would drop the focus to the page with the button: hand it to the stage
  // heading first. A click can focus the button too, and must not scroll the room.
  function closeReminder(e: MouseEvent & { currentTarget: HTMLButtonElement }) {
    const button = e.currentTarget;
    if (document.activeElement === button) document.getElementById("stage-title")?.focus({ preventScroll: !button.matches(":focus-visible") });
    void store.saveSettings({ discordShareReminder: false });
  }
</script>

<svelte:window onclick={(e) => { if (!within(e.target)) pinned = false; }} onkeydown={(e) => { if (e.key === "Escape") escape(); }} />

{#if words}
  <span
    class="hazard"
    role="presentation"
    class:open={pinned}
    class:hush={dismissed}
    bind:this={box}
    onpointerenter={() => (dismissed = false)}
    onfocusin={() => (dismissed = false)}
    onfocusout={(e) => { if (!within(e.relatedTarget)) pinned = false; }}
  >
    <button type="button" class="mark" data-testid="discord-warning" aria-label="Discord warning" aria-describedby={describedBy} onclick={toggle}><Icon name="warning" /></button>
    <span class="toast" data-testid="discord-toast">
      <span aria-hidden="true"><b>{words.lead}</b> {words.rest}</span>
      {#if store.discordWarning === "reminder"}
        <button type="button" class="icon-btn close" data-testid="discord-warning-close" aria-label="Close the Discord reminder" onclick={closeReminder}><Icon name="close" /></button>
      {/if}
    </span>
  </span>
{/if}

<style>
  .hazard { position: relative; flex: none; display: inline-flex; }
  .mark {
    display: inline-grid; place-items: center; width: var(--control-h); height: var(--control-h); padding: 0;
    border: 1px solid var(--amber); border-radius: 10px; background: var(--amber-bg); color: var(--amber-text);
  }
  .toast {
    position: absolute; z-index: 50; top: calc(100% + 8px); left: 0; width: min(320px, calc(100vw - 28px));
    display: flex; align-items: flex-start; gap: 8px; padding: 10px 12px; font-size: 13px;
    border: 1px solid var(--amber); border-radius: 12px; background: var(--surface); box-shadow: var(--shadow);
    opacity: 0; pointer-events: none; transition: opacity 0.12s;
  }
  /* The pointer crosses the gap between the icon and the toast without leaving them. */
  .toast::before { content: ""; position: absolute; left: 0; right: 0; bottom: 100%; height: 9px; }
  .hazard:hover .toast, .hazard.open .toast { opacity: 1; pointer-events: auto; }
  /* A rule of its own: a webview without `:has()` drops the whole rule, and must keep the two above. */
  .hazard:has(:focus-visible) .toast { opacity: 1; pointer-events: auto; }
  .hazard.hush .toast { opacity: 0; pointer-events: none; }
  .close { flex: none; margin: -4px -6px -4px auto; }
</style>
