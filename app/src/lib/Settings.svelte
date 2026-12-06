<script lang="ts">
  import { onMount, tick } from "svelte";
  import { store } from "./store.svelte";
  import { updater } from "./updater.svelte";
  import Icon from "./Icon.svelte";
  import Toasts from "./Toasts.svelte";
  import UpdateSettings from "./UpdateSettings.svelte";

  let dlg: HTMLDialogElement;

  onMount(() => dlg.showModal());

  // Esc and the close button both end here. The gear that opened Settings may have gone with
  // the lobby or the room, so focus whichever gear the page shows now.
  async function onclose() {
    store.settingsOpen = false;
    await tick();
    document.querySelector<HTMLElement>('[data-testid="settings-button"]')?.focus();
  }

  // A modal dialog already makes the page behind it inert. This also keeps Tab from leaving the
  // dialog for the webview's host window, and brings focus back if it fell out.
  function trap(e: KeyboardEvent) {
    if (e.key !== "Tab") return;
    const all = dlg.querySelectorAll<HTMLElement>("button, [href], input, select, textarea, [tabindex]:not([tabindex='-1'])");
    const els = [...all].filter((el) => !el.matches(":disabled") && el.getClientRects().length > 0);
    if (!els.length) return;
    const first = els[0];
    const last = els[els.length - 1];
    const at = document.activeElement;
    const inside = at instanceof HTMLElement && dlg.contains(at) && at !== dlg;
    if (e.shiftKey && (!inside || at === first)) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && (!inside || at === last)) {
      e.preventDefault();
      first.focus();
    }
  }
</script>

<dialog bind:this={dlg} class="settings card" data-testid="settings" aria-labelledby="settings-title" {onclose} onkeydown={trap}>
  <header>
    <h2 id="settings-title">Settings</h2>
    <button type="button" class="icon-btn" data-testid="settings-close" aria-label="Close settings" onclick={() => dlg.close()}><Icon name="close" /></button>
  </header>

  <!-- One section per area: a <section> labelled by its <h3>, with its controls in a component
       of their own when they need more than a few lines. -->
  <section aria-labelledby="settings-updates">
    <h3 id="settings-updates" class="card-title">Updates</h3>
    <UpdateSettings />
  </section>

  <section aria-labelledby="settings-about">
    <h3 id="settings-about" class="card-title">About</h3>
    <dl>
      <dt>App</dt>
      <dd data-testid="settings-app">{updater.name}</dd>
      <dt>Version</dt>
      <dd class="num" data-testid="settings-version">{updater.version || "Unknown"}</dd>
      <dt>Channel</dt>
      <dd data-testid="settings-channel">
        {#if updater.channel === "dev"}
          Dev <span class="muted">· follows every change merged to main, and joins rooms only with other dev builds</span>
        {:else}
          Release <span class="muted">· follows published releases</span>
        {/if}
      </dd>
    </dl>
  </section>

  <Toasts />
</dialog>

<style>
  .settings {
    width: min(460px, calc(100vw - 32px)); max-height: calc(100vh - 32px); padding: 18px; margin: auto;
    display: flex; flex-direction: column; gap: 18px;
    color: var(--text); box-shadow: var(--shadow); overflow: auto;
  }
  .settings:not([open]) { display: none; }
  .settings::backdrop { background: rgba(5, 6, 10, 0.6); backdrop-filter: blur(3px); }
  header { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  h2 { margin: 0; font-size: 17px; }
  section { display: flex; flex-direction: column; gap: 10px; padding-top: 14px; border-top: 1px solid var(--border); }
  dl { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 6px 16px; margin: 0; font-size: 13px; }
  dt { color: var(--muted); }
  dd { margin: 0; overflow-wrap: anywhere; }
</style>
