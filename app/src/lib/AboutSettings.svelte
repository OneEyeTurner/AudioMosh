<script lang="ts">
  import { tick } from "svelte";
  import * as api from "./api";
  import { store } from "./store.svelte";
  import { updater } from "./updater.svelte";
  import { devBuild } from "./update";
  import { silencing } from "./silencing.svelte";
  import Icon from "./Icon.svelte";
  import SilencingTest from "./SilencingTest.svelte";

  let confirming = $state(false);
  let resetting = $state(false);
  let resetBtn = $state<HTMLButtonElement>();
  let cancelBtn = $state<HTMLButtonElement>();

  async function open(what: () => Promise<void>) {
    try {
      await what();
    } catch (e) {
      store.toast(e instanceof Error ? e.message : String(e));
    }
  }

  async function ask() {
    confirming = true;
    await tick();
    cancelBtn?.focus();
  }
  async function settle(reset: boolean) {
    if (reset) {
      resetting = true;
      const ok = await store.resetSettings();
      resetting = false;
      if (ok) {
        store.toast("Settings are back to their defaults.", "info");
        // The default follows stable releases.
        updater.switched("stable");
      }
    }
    confirming = false;
    await tick();
    resetBtn?.focus();
  }
</script>

<dl>
  <dt>App</dt>
  <dd data-testid="settings-app">AudioMosh{#if devBuild(updater.version)} <span class="muted">· dev build</span>{/if}</dd>
  <dt>Version</dt>
  <dd class="num" data-testid="settings-version">{updater.version || "Unknown"}</dd>
  <dt>Channel</dt>
  <dd data-testid="settings-channel">
    {#if updater.channel === "dev"}
      Dev builds <span class="muted">· follows every change merged to main</span>
    {:else}
      Stable <span class="muted">· follows published releases</span>
    {/if}
  </dd>
</dl>

<div class="actions">
  <button type="button" class="btn btn-sm" data-testid="settings-releases" onclick={() => void open(() => api.openPage("releases"))}>
    <Icon name="external" size={14} />Releases
  </button>
  <button type="button" class="btn btn-sm" data-testid="settings-repo" onclick={() => void open(() => api.openPage("repo"))}>
    <Icon name="external" size={14} />Source code
  </button>
</div>

<div class="log">
  <div class="actions">
    <button type="button" class="btn btn-sm" data-testid="settings-show-log" aria-describedby="settings-log-help" onclick={() => void open(api.showLog)}>Show log</button>
  </div>
  <p class="help" id="settings-log-help">
    If a share or the stage hand-off goes wrong, send this file to whoever is helping you. It holds the apps and devices you share, other apps with sound, the media players Windows lists and whether they matched, and capture and hand-off steps and errors. It never holds room links, sign-in tokens or song titles. Nothing is sent anywhere unless you send the file.
  </p>
</div>

{#if store.appInfo?.silencingTest}
  <SilencingTest
    offer={store.appInfo.silencingTest}
    view={silencing.view}
    apps={{ list: store.apps, loading: store.appsLoading, error: store.appsError }}
    onexplain={(test) => silencing.explain(test)}
    onrefresh={() => void store.loadApps(true)}
    onrun={(test, app) => void silencing.run(test, app)}
    onanswer={(heard) => void silencing.answer(heard)}
    oncameback={(back) => void silencing.cameBack(back)}
    onstop={() => void silencing.stop()}
    onclose={() => silencing.close()}
  />
{/if}

{#if confirming}
  <div class="confirm" role="group" aria-labelledby="settings-reset-q">
    <p id="settings-reset-q">Put every setting back to its default? This includes your name, audio defaults and appearance, and you get a new random alien.</p>
    <div class="actions">
      <button type="button" class="btn btn-sm btn-danger solid" data-testid="settings-reset-confirm" disabled={resetting} onclick={() => void settle(true)}>
        {resetting ? "Resetting…" : "Reset"}
      </button>
      <button type="button" class="btn btn-sm" data-testid="settings-reset-cancel" bind:this={cancelBtn} disabled={resetting} onclick={() => void settle(false)}>Cancel</button>
    </div>
  </div>
{:else}
  <div class="actions">
    <button type="button" class="btn btn-sm btn-danger" data-testid="settings-reset" bind:this={resetBtn} onclick={() => void ask()}>Reset all settings…</button>
  </div>
{/if}

<style>
  dl { display: grid; grid-template-columns: max-content minmax(0, 1fr); gap: 6px 16px; margin: 0; font-size: 13px; }
  dt { color: var(--muted); }
  dd { margin: 0; overflow-wrap: anywhere; }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
  .log { display: flex; flex-direction: column; gap: 6px; }
  .log p { margin: 0; }
  .confirm {
    display: flex; flex-direction: column; gap: 10px; padding: 10px 12px; font-size: 13px;
    border: 1px solid var(--red); border-radius: var(--radius-sm); background: var(--surface-2);
  }
</style>
