<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { store } from "./lib/store.svelte";
  import { ZOOM, resolveMotion, resolveTheme } from "./lib/appearance";
  import { updater } from "./lib/updater.svelte";
  import { youtube } from "./lib/youtube.svelte";
  import { library } from "./lib/library.svelte";
  import LibraryPanel from "./lib/LibraryPanel.svelte";
  import Lobby from "./lib/Lobby.svelte";
  import Room from "./lib/Room.svelte";
  import Settings from "./lib/Settings.svelte";
  import Toasts from "./lib/Toasts.svelte";
  import UpdateBanner from "./lib/UpdateBanner.svelte";
  import MoveNotice from "./lib/MoveNotice.svelte";

  // Appearance follows Settings, and the system where Settings says System.
  const lightQuery = matchMedia("(prefers-color-scheme: light)");
  const reduceQuery = matchMedia("(prefers-reduced-motion: reduce)");
  let systemLight = $state(lightQuery.matches);
  let systemReduce = $state(reduceQuery.matches);
  onMount(() => {
    const onLight = () => (systemLight = lightQuery.matches);
    const onReduce = () => (systemReduce = reduceQuery.matches);
    lightQuery.addEventListener("change", onLight);
    reduceQuery.addEventListener("change", onReduce);
    return () => {
      lightQuery.removeEventListener("change", onLight);
      reduceQuery.removeEventListener("change", onReduce);
    };
  });
  $effect(() => {
    const root = document.documentElement;
    root.dataset.theme = resolveTheme(store.settings.theme, systemLight);
    root.dataset.accent = store.settings.accent;
    root.dataset.motion = resolveMotion(store.settings.motion, systemReduce);
  });
  const zoom = $derived(ZOOM[store.settings.textSize]);
  $effect(() => {
    getCurrentWebview()
      .setZoom(zoom)
      .catch(() => store.toast("Could not change the text size."));
  });

  onMount(() => {
    const off = store.init();
    const stopUpdates = updater.start();
    const offTools = youtube.start();
    const offLibrary = library.start();
    return () => {
      stopUpdates();
      void off.then((f) => f());
      void offTools.then((f) => f());
      void offLibrary.then((f) => f());
    };
  });
</script>

<div class="shell">
  <MoveNotice />
  <UpdateBanner />
  <div class="view" id="main-view">{#if store.phase === "room" && store.view}<Room />{:else}<Lobby />{/if}</div>
</div>
<!-- A modal dialog makes the page behind it inert, so Settings and the library show the toasts
     while one is open. -->
{#if store.settingsOpen}<Settings />{:else if library.open}<LibraryPanel />{:else}<Toasts />{/if}

<style>
  .shell { height: 100%; display: flex; flex-direction: column; }
  .view { flex: 1; min-height: 0; }
</style>
