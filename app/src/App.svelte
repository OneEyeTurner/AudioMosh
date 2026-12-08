<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { store } from "./lib/store.svelte";
  import { ZOOM, resolveMotion, resolveTheme } from "./lib/appearance";
  import { album } from "./lib/album.svelte";
  import { albumTokens } from "./lib/theme";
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
  // The root's custom properties the album sets, so the next run can take back the ones it no
  // longer sets. This effect is the only writer of them.
  let albumSet: string[] = [];
  $effect(() => {
    const root = document.documentElement;
    const theme = resolveTheme(store.settings.theme, systemLight);
    root.dataset.theme = theme;
    // Album art shows violet until a cover with color is on stage.
    root.dataset.accent = store.settings.albumAccent ? "violet" : store.settings.accent;
    root.dataset.motion = resolveMotion(store.settings.motion, systemReduce);
    // With Album art and a cover that has color, the cover's tokens replace violet's. Otherwise
    // `app.css` shows the accent's own.
    const tokens = store.settings.albumAccent && album.palette ? albumTokens(album.palette, theme) : {};
    for (const k of albumSet) if (!(k in tokens)) root.style.removeProperty(k);
    for (const [k, v] of Object.entries(tokens)) root.style.setProperty(k, v);
    albumSet = Object.keys(tokens);
    if (albumSet.length) root.dataset.mood = "album";
    else delete root.dataset.mood;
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
