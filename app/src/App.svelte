<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import { store } from "./lib/store.svelte";
  import { ZOOM, resolveMotion, resolveTheme } from "./lib/appearance";
  import { album } from "./lib/album.svelte";
  import { look } from "./lib/theme";
  import { updater } from "./lib/updater.svelte";
  import { youtube } from "./lib/youtube.svelte";
  import { library } from "./lib/library.svelte";
  import { beat } from "./lib/beat.svelte";
  import { setMenu } from "./lib/api";
  import { openMenu } from "./lib/lasers";
  import { favorites } from "./lib/favorites.svelte";
  import { silencing } from "./lib/silencing.svelte";
  import Backdrop from "./lib/Backdrop.svelte";
  import FavoritesPanel from "./lib/FavoritesPanel.svelte";
  import LibraryPanel from "./lib/LibraryPanel.svelte";
  import Lobby from "./lib/Lobby.svelte";
  import Room from "./lib/Room.svelte";
  import Settings from "./lib/Settings.svelte";
  import TemperSheet from "./lib/TemperSheet.svelte";
  import Toasts from "./lib/Toasts.svelte";
  import UpdateBanner from "./lib/UpdateBanner.svelte";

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
  // AudioMosh died while the silencing test had a player muted: ask how the player fared.
  const silenced = $derived(store.appInfo?.silencingLeft);
  $effect(() => {
    if (silenced) untrack(() => silencing.relaunched(silenced));
  });
  // The room's look: the ground the backdrop paints, and the color tokens that sit on it. With Album
  // art off, or no cover on stage, it is the default ground.
  const theme = $derived(resolveTheme(store.settings.theme, systemLight));
  const motion = $derived(resolveMotion(store.settings.motion, systemReduce));
  // Every saved setting replaces `store.settings`, but `art` keeps its value through those saves, so
  // the look, and the backdrop's fade, run again only when the art or the theme changes.
  const art = $derived(store.settings.albumAccent ? album.art : null);
  const room = $derived(look(art, theme));
  // The root's custom properties the look sets, so the next run can take back the ones it no longer
  // sets (a cover's accent when the cover goes). This effect is the only writer of them.
  let lookSet: string[] = [];
  $effect(() => {
    const root = document.documentElement;
    root.dataset.theme = theme;
    // Album art shows violet until a cover with color is on stage.
    root.dataset.accent = store.settings.albumAccent ? "violet" : store.settings.accent;
    root.dataset.motion = motion;
    const tokens = room.tokens;
    for (const k of lookSet) if (!(k in tokens)) root.style.removeProperty(k);
    for (const [k, v] of Object.entries(tokens)) root.style.setProperty(k, v);
    lookSet = Object.keys(tokens);
    if (art?.palette) root.dataset.mood = "album";
    else delete root.dataset.mood;
  });
  const zoom = $derived(ZOOM[store.settings.textSize]);
  $effect(() => {
    getCurrentWebview()
      .setZoom(zoom)
      .catch(() => store.toast("Could not change the text size."));
  });

  // Tells Rust which menu covers the room here, so friends see your alien at work at the control
  // that opens it. Rust keeps it for the next room, and tells the room only while "Show the room
  // when I'm in a menu" is on.
  const menu = $derived(openMenu({ temperament: store.temperOpen, settings: store.settingsOpen, library: library.open, favorites: favorites.open, share: store.shareSheet, invite: store.invitePanel || store.inviteFriendsOpen, sequencer: store.sequencerOpen }));
  $effect(() => void setMenu(menu).catch(() => {}));

  onMount(() => {
    const off = store.init();
    const stopUpdates = updater.start();
    const offTools = youtube.start();
    const offLibrary = library.start();
    const stopBeat = beat.start();
    return () => {
      stopBeat();
      stopUpdates();
      void off.then((f) => f());
      void offTools.then((f) => f());
      void offLibrary.then((f) => f());
    };
  });
</script>

<Backdrop ground={room.ground} {motion} reacts={store.settings.albumAccent && store.settings.backgroundReacts} />
<div class="shell">
  <UpdateBanner />
  <div class="view" id="main-view">{#if store.phase === "room" && store.view}<Room />{:else}<Lobby />{/if}</div>
</div>
<!-- A modal dialog makes the page behind it inert, so Settings, the library, the favorites and
     Invite friends show the toasts while one is open. The temperament sheet opens over Settings or the room and
     shows them itself. -->
{#if store.settingsOpen}<Settings />{:else if library.open}<LibraryPanel />{:else if favorites.open}<FavoritesPanel />{:else if !store.temperOpen && !store.inviteFriendsOpen}<Toasts />{/if}
{#if store.temperOpen}<TemperSheet />{/if}

<style>
  /* Above the backdrop, which sits fixed behind everything at z-index 0. */
  .shell { position: relative; z-index: 1; height: 100%; display: flex; flex-direction: column; }
  .view { flex: 1; min-height: 0; }
</style>
