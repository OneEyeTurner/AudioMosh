<script lang="ts">
  import { onMount } from "svelte";
  import { store } from "./lib/store.svelte";
  import { updater } from "./lib/updater.svelte";
  import Lobby from "./lib/Lobby.svelte";
  import Room from "./lib/Room.svelte";
  import Settings from "./lib/Settings.svelte";
  import Toasts from "./lib/Toasts.svelte";
  import UpdateBanner from "./lib/UpdateBanner.svelte";

  onMount(() => {
    const off = store.init();
    const stopUpdates = updater.start();
    return () => {
      stopUpdates();
      void off.then((f) => f());
    };
  });
</script>

<div class="shell">
  <UpdateBanner />
  <div class="view" id="main-view">{#if store.phase === "room" && store.view}<Room />{:else}<Lobby />{/if}</div>
</div>
<Toasts />
{#if store.settingsOpen}<Settings />{/if}

<style>
  .shell { height: 100%; display: flex; flex-direction: column; }
  .view { flex: 1; min-height: 0; }
</style>
